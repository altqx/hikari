#include "hikari/application/audio_display.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/generated_runs.h"
#include "hikari/application/karaoke_syllables.h"
#include "hikari/application/node_effects.h"
#include "hikari/application/node_graph.h"
#include "hikari/application/node_graph_editing.h"
#include "hikari/application/node_graph_library.h"
#include "hikari/application/node_math.h"
#include "hikari/application/node_random.h"
#include "hikari/application/plugin_content.h"
#include "hikari/application/script_resolution.h"
#include "hikari/application/typesetting_graphs.h"
#include "hikari/application/typesetting_line.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"

#include <gtest/gtest.h>

#include <algorithm>
#include <atomic>
#include <cctype>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <random>
#include <fstream>
#include <map>
#include <mutex>
#include <set>
#include <sstream>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

using namespace hikari;
using namespace hikari::application;
using json::Json;

namespace {

// MUST KILL: a third copy of karaoke_templater_tests' textExtents fake.
class FakeMeasure : public TextMeasurePort {
public:
    std::optional<TextExtents> measure(const std::vector<std::string> &style, const std::string &text) override
    {
        ++calls;
        const auto number = [&](std::size_t i) { return i < style.size() ? std::stod(style[i]) : 0.0; };
        const double size = number(2), scaleX = number(11) / 100, scaleY = number(12) / 100, spacing = number(13);
        double ems = 0;
        int chars = 0;
        for (std::size_t at = 0; at < text.size();) {
            const auto c = static_cast<unsigned char>(text[at]);
            const std::size_t n = c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4;
            char32_t cp = n == 1 ? c : c & (0x3F >> (n - 1));
            for (std::size_t k = 1; k < n && at + k < text.size(); ++k)
                cp = (cp << 6) | (static_cast<unsigned char>(text[at + k]) & 0x3F);
            ems += cp >= 0x2E80 ? 1.0 : 0.55;
            ++chars;
            at += n;
        }
        return TextExtents{ems * size * scaleX + spacing * chars, size * scaleY, size * 0.21, 0};
    }
    int calls = 0;
};

std::string readFile(const std::string &path)
{
    std::ifstream in(path, std::ios::binary);
    std::stringstream text;
    text << in.rdbuf();
    return text.str();
}

core::Document load(std::string_view text)
{
    std::vector<std::byte> bytes(text.size());
    std::memcpy(bytes.data(), text.data(), text.size());
    return core::loadAss(bytes).document;
}

std::string text(const std::vector<std::byte> &bytes)
{
    return std::string(reinterpret_cast<const char *>(bytes.data()), bytes.size());
}

std::string narrow(const std::u8string &s)
{
    return std::string(s.begin(), s.end());
}

NodeGraph graphOf(std::string_view json)
{
    auto graph = parseGraph(json);
    EXPECT_TRUE(graph) << (graph ? "" : graph.error().node + " " + graph.error().message);
    return graph ? *graph : NodeGraph{};
}

std::string commentLine(std::string_view effect, std::string_view body)
{
    return "Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0," + std::string(effect) + "," + std::string(body) + "\n";
}

core::Document fixtureWith(const std::string &lines)
{
    std::string fixture = readFile(HIKARI_KARAOKE_PRESET_FIXTURES "/fixture.ass");
    fixture.insert(fixture.find("Dialogue: "), lines);
    return load(fixture);
}

std::vector<std::string> goldenLines(const std::string &file, std::string_view name)
{
    std::vector<std::string> out;
    std::istringstream in(readFile(HIKARI_KARAOKE_PRESET_FIXTURES "/" + file));
    for (std::string line; std::getline(in, line);) {
        if (!line.empty() && line.back() == '\r')
            line.pop_back();
        const auto fx = line.find(",fx,");
        if (line.starts_with("Dialogue: ") && fx != std::string::npos)
            out.push_back(line.replace(fx, 4, ",fx " + std::string(name) + ","));
    }
    return out;
}

std::vector<std::string> linesOf(const NodeEffectRun &run)
{
    std::vector<std::string> out;
    for (const core::LineRecord &line : run.lines)
        out.push_back(narrow(core::legacy::assLineText(line)));
    return out;
}

core::LineId graphLineOf(const core::Document &doc, std::u8string_view name)
{
    for (const DocumentGraph &g : documentGraphs(doc))
        if (g.name == name)
            return g.line;
    ADD_FAILURE() << "no graph " << narrow(std::u8string(name));
    return {};
}

NodeEffectRun runGraph(const core::Document &doc, std::u8string_view name, NodeEffectOptions options = {})
{
    static FakeMeasure measure;
    if (!options.measure)
        options.measure = &measure;
    auto run = runDocumentGraph(doc, graphLineOf(doc, name), options);
    EXPECT_TRUE(run) << (run ? "" : run.error().message);
    if (!run)
        return {};
    for (const NodeEffectProblem &p : run->problems)
        ADD_FAILURE() << "problem at " << p.node << ": " << p.message;
    return std::move(*run);
}

std::string_view presetGraph(std::string_view templateFile)
{
    for (const NodeGraphPreset &p : nodeGraphPresets())
        if (p.templateFile == templateFile)
            return p.graph;
    ADD_FAILURE() << "no preset graph for " << templateFile;
    return {};
}

const std::string_view kClassicFill = presetGraph("01-classic-fill.ass");
const std::string_view kBounce = presetGraph("05-bounce.ass");
const std::string_view kSparkles = presetGraph("07-sparkles.ass");
const std::string_view kFallingLetters = presetGraph("09-falling-letters.ass");
const std::string_view kPalette = presetGraph("10-palette.ass");
const std::string_view kStaggeredFade = presetGraph("02-staggered-fade.ass");
const std::string_view kColourSweep = presetGraph("03-colour-sweep.ass");
const std::string_view kScalePop = presetGraph("04-scale-pop.ass");
const std::string_view kGlow = presetGraph("06-glow.ass");
const std::string_view kEcho = presetGraph("08-echo.ass");

struct Preset {
    const char *golden;
    const char *name;
    std::string_view graph;
    int templateAndCodeLines;
};

const Preset kPresets[] = {
    {"01-classic-fill.out.ass", "fill", kClassicFill, 2},
    {"05-bounce.out.ass", "bounce", kBounce, 4},
    {"07-sparkles.out.ass", "sparkles", kSparkles, 2},
    {"09-falling-letters.out.ass", "letters", kFallingLetters, 1},
    {"10-palette.out.ass", "palette", kPalette, 3},
    {"02-staggered-fade.out.ass", "stagger", kStaggeredFade, 1},
    {"03-colour-sweep.out.ass", "sweep", kColourSweep, 2},
    {"04-scale-pop.out.ass", "pop", kScalePop, 1},
    {"06-glow.out.ass", "glow", kGlow, 2},
    {"08-echo.out.ass", "echo", kEcho, 2},
};

core::Document presetDocument(const Preset &p)
{
    std::string lines = commentLine("graph " + std::string(p.name), graphText(graphOf(p.graph)));
    for (int i = 1; i < p.templateAndCodeLines; ++i)
        lines += commentLine("", "");
    return fixtureWith(lines);
}

std::u8string wide(std::string_view s)
{
    return std::u8string(s.begin(), s.end());
}

}

class NodeEffectPreset : public testing::TestWithParam<Preset> {};

TEST_P(NodeEffectPreset, GivesTheTemplatersLinesByteForByte)
{
    const Preset &p = GetParam();
    const core::Document doc = presetDocument(p);
    const NodeEffectRun run = runGraph(doc, wide(p.name));
    EXPECT_EQ(linesOf(run), goldenLines(p.golden, p.name));
    EXPECT_EQ(run.sources.size(), 3u) << "the Other Line is not the graph's Style";
}

INSTANTIATE_TEST_SUITE_P(KaraokePresets, NodeEffectPreset, testing::ValuesIn(kPresets),
                         [](const testing::TestParamInfo<Preset> &info) { return std::string(info.param.name); });

TEST(NodeEffects, ATraceRecordsWhatEachNodeGaveOnTheFirstLine)
{
    const core::Document doc = presetDocument(kPresets[4]);
    NodeValueTrace trace;
    NodeEffectOptions options;
    options.trace = &trace;
    const NodeEffectRun traced = runGraph(doc, u8"palette", options);
    EXPECT_EQ(linesOf(traced), linesOf(runGraph(doc, u8"palette"))) << "a trace changes nothing";
    ASSERT_TRUE(trace.values.contains("palette"));
    EXPECT_TRUE(std::holds_alternative<NodeColour>(trace.values["palette"].at("value")));
    EXPECT_TRUE(std::holds_alternative<NodeTags>(trace.values["k"].at("tags")));
    EXPECT_FALSE(trace.values.contains("emit")) << "an Emit has no outputs";
}

TEST(NodeEffects, GroupingNodesChangesNoLine)
{
    const std::vector<std::string> chosen{"place", "palette", "fill", "fade"};
    const auto grouped = groupedNodes(graphOf(kPalette), chosen, "colour");
    ASSERT_TRUE(grouped);
    EXPECT_TRUE(validateGraph(*grouped).empty());
    const core::Document flat = presetDocument(kPresets[4]);
    const core::Document inGroup = fixtureWith(commentLine("graph palette", graphText(*grouped)) + commentLine("", "") +
                                               commentLine("", ""));
    EXPECT_EQ(linesOf(runGraph(inGroup, u8"palette")), linesOf(runGraph(flat, u8"palette")));
}

TEST(NodeEffects, TheSameGraphGivesTheSameLinesOnEveryRunAndThreadCount)
{
    const core::Document doc = presetDocument(kPresets[2]);
    NodeEffectOptions one;
    one.threads = 1;
    NodeEffectOptions many;
    many.threads = 8;
    const auto a = linesOf(runGraph(doc, u8"sparkles", one));
    EXPECT_EQ(a, linesOf(runGraph(doc, u8"sparkles", many)));
    EXPECT_EQ(a, linesOf(runGraph(doc, u8"sparkles", one)));
}

TEST(NodeEffects, ARunCountsTheLinesItFinished)
{
    const core::Document doc = presetDocument(kPresets[2]);
    NodeEffectProgress progress;
    NodeEffectOptions options;
    options.progress = &progress;
    const NodeEffectRun run = runGraph(doc, u8"sparkles", options);
    EXPECT_TRUE(run.ran);
    EXPECT_EQ(progress.total.load(), run.sources.size());
    EXPECT_EQ(progress.done.load(), run.sources.size());
}

TEST(NodeEffects, AStoppedRunAppliesNothing)
{
    const core::Document doc = presetDocument(kPresets[2]);
    NodeEffectProgress progress;
    progress.stop = true;
    NodeEffectOptions options;
    options.progress = &progress;
    const NodeEffectRun run = runGraph(doc, u8"sparkles", options);
    EXPECT_FALSE(run.ran);
    EXPECT_TRUE(run.lines.empty());
    EXPECT_EQ(progress.done.load(), 0u);
}

namespace {

constexpr std::string_view kRandom =R"({"format": 1, "seed": 7, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "three", "type": "units.repeat", "fields": {"count": 3}},
    {"id": "rise", "type": "math.random", "fields": {"min": -20, "max": 20, "step": 1}},
    {"id": "blur", "type": "math.random", "fields": {"min": 0, "max": 2, "scope": "unit", "seed": 1}},
    {"id": "fsp", "type": "tags.tag", "fields": {"tag": "fsp"}},
    {"id": "be", "type": "tags.tag", "fields": {"tag": "blur"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "syl.units", "to": "three.units"}, {"from": "rise.value", "to": "fsp.value"},
    {"from": "fsp.tags", "to": "be.before"}, {"from": "blur.value", "to": "be.value"},
    {"from": "three.units", "to": "emit.units"}, {"from": "be.tags", "to": "emit.tags"}]})";

std::vector<std::string> randomRun(std::int64_t seed, unsigned threads)
{
    NodeGraph graph = graphOf(kRandom);
    graph.seed = seed;
    const core::Document doc = fixtureWith(commentLine("graph sparkle", graphText(graph)));
    NodeEffectOptions options;
    options.threads = threads;
    return linesOf(runGraph(doc, u8"sparkle", options));
}

}

TEST(NodeEffects, CharUnitsAreWholeGraphemeClusters)
{
    std::string fixture = readFile(HIKARI_KARAOKE_PRESET_FIXTURES "/fixture.ass");
    fixture.erase(fixture.find("Dialogue: "));
    fixture += commentLine("graph letters", graphText(graphOf(kFallingLetters)));
    fixture += "Dialogue: 0,0:00:01.00,0:00:04.00,Romaji,,0,0,0,,{\\k40}กิน{\\k60}น้ำ{\\k30}e\u0301\U0001F600ab\n";
    std::vector<std::string> chars;
    for (const std::string &line : linesOf(runGraph(load(fixture), u8"letters")))
        chars.push_back(line.substr(line.rfind('}') + 1));
    EXPECT_EQ(chars, (std::vector<std::string>{"กิ", "น", "น้ำ", "e\u0301", "\U0001F600", "a", "b"}));
}

TEST(NodeEffects, RandomNumbersComeOnlyFromTheSeed)
{
    const auto a = randomRun(7, 1);
    ASSERT_EQ(a.size(), 3u * 17u);
    EXPECT_EQ(a, randomRun(7, 4));
    EXPECT_NE(a, randomRun(8, 1));
    const auto blurOf = [](const std::string &line) { return line.substr(line.find("\\blur")); };
    EXPECT_EQ(blurOf(a[0]), blurOf(a[1]));
    EXPECT_EQ(blurOf(a[1]), blurOf(a[2]));
    bool differs = false;
    for (std::size_t k = 0; k + 1 < a.size(); k += 3)
        differs = differs || a[k].substr(0, a[k].find("\\blur")) != a[k + 1].substr(0, a[k + 1].find("\\blur"));
    EXPECT_TRUE(differs);
}

TEST(NodeEffects, RegeneratingOneGraphLeavesAnothersLinesAlone)
{
    core::Document doc = fixtureWith(commentLine("graph fill", graphText(graphOf(kClassicFill))) +
                                     commentLine("graph bounce", graphText(graphOf(kBounce))));
    ASSERT_TRUE(applyNodeEffect(doc, runGraph(doc, u8"fill")));
    ASSERT_TRUE(applyNodeEffect(doc, runGraph(doc, u8"bounce")));
    const auto ofGraph = [&](std::u8string_view name) {
        std::vector<std::string> out;
        for (const core::LineRecord *l : doc.lines())
            if (isGeneratedBy(*l, name))
                out.push_back(narrow(core::legacy::assLineText(*l)));
        return out;
    };
    const auto bounce = ofGraph(u8"bounce");
    const auto fill = ofGraph(u8"fill");
    ASSERT_EQ(bounce.size(), 4u * 17u);
    ASSERT_EQ(fill.size(), 3u);

    NodeGraph changed = graphOf(kClassicFill);
    changed.nodes[6].fields["fade_in"] = Json(500);
    doc.editLine(graphLineOf(doc, u8"fill"), [&](core::LineRecord &l) { l.text = wide(graphText(changed)); });
    ASSERT_TRUE(applyNodeEffect(doc, runGraph(doc, u8"fill")));
    EXPECT_EQ(ofGraph(u8"bounce"), bounce);
    const auto refilled = ofGraph(u8"fill");
    ASSERT_EQ(refilled.size(), 3u);
    EXPECT_NE(refilled, fill);
    EXPECT_NE(refilled[0].find("\\fad(500,300)"), std::string::npos);
}

TEST(NodeEffects, ApplyCommentsOutTheSourcesAndAReRunChangesNothing)
{
    core::Document doc = presetDocument(kPresets[0]);
    const NodeEffectRun run = runGraph(doc, u8"fill");
    ASSERT_TRUE(applyNodeEffect(doc, run));
    int karaoke = 0;
    for (const core::LineRecord *l : doc.lines())
        if (l->comment && l->effect == u8"karaoke")
            ++karaoke;
    EXPECT_EQ(karaoke, 3);
    const std::string once = text(core::encodeAss(doc));
    ASSERT_TRUE(applyNodeEffect(doc, runGraph(doc, u8"fill")));
    EXPECT_EQ(text(core::encodeAss(doc)), once);

    core::Document reread = load(once);
    std::set<core::LineId> second;
    for (const core::LineRecord *l : reread.lines())
        if (l->comment && l->effect == u8"karaoke" && second.empty())
            second.insert(l->id);
    NodeEffectOptions only;
    only.sources = second;
    const NodeEffectRun owners = runGraph(reread, u8"fill");
    const NodeEffectRun some = runGraph(reread, u8"fill", only);
    ASSERT_EQ(some.lines.size(), 1u);
    ASSERT_TRUE(applyNodeEffect(reread, some, &owners));
    EXPECT_EQ(text(core::encodeAss(reread)), once);
}

TEST(NodeEffects, ApplyIsOneUndoStep)
{
    EditSession session(presetDocument(kPresets[1]));
    const std::string before = text(core::encodeAss(session.document()));
    const NodeEffectRun run = runGraph(session.document(), u8"bounce");
    ASSERT_TRUE(applyNodeEffect(session, run));
    EXPECT_NE(text(core::encodeAss(session.document())), before);
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(text(core::encodeAss(session.document())), before);
}

namespace {

core::Document withoutPlayRes(const core::Document &doc)
{
    std::string ass = text(core::encodeAss(doc));
    for (const std::string_view key : {"PlayResX: 1280", "PlayResY: 720"}) {
        const auto at = ass.find(key);
        ass.erase(at, ass.find('\n', at) + 1 - at);
    }
    return load(ass);
}

}

TEST(NodeEffects, ApplyIntoAFileWithoutPlayResWritesThePlayersSizeInTheSameStep)
{
    EditSession session(withoutPlayRes(presetDocument(kPresets[1])));
    ASSERT_TRUE(lacksScriptResolution(writtenScriptResolution(session.document())));
    const std::string before = text(core::encodeAss(session.document()));
    const NodeEffectRun run = runGraph(session.document(), u8"bounce");
    ASSERT_EQ(run.resolution, (Resolution{384, 288}));
    ASSERT_TRUE(applyNodeEffect(session, run));
    EXPECT_EQ(writtenScriptResolution(session.document()), (Resolution{384, 288}));
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(text(core::encodeAss(session.document())), before);
}

TEST(NodeEffects, AFileWithoutPlayResThatGetsNoLinesSavesAsItWas)
{
    core::Document doc = withoutPlayRes(presetDocument(kPresets[1]));
    const std::string before = text(core::encodeAss(doc));
    NodeEffectOptions none;
    none.sources = std::set<core::LineId>{};
    const NodeEffectRun run = runGraph(doc, u8"bounce", none);
    EXPECT_TRUE(run.lines.empty());
    EXPECT_FALSE(applyNodeEffect(doc, run));
    EXPECT_EQ(text(core::encodeAss(doc)), before);
}

TEST(NodeEffects, GeneratedLinesFoldInTheGrid)
{
    core::Document doc = presetDocument(kPresets[0]);
    const NodeEffectRun run = runGraph(doc, u8"fill");
    for (const core::LineRecord &l : run.lines)
        EXPECT_TRUE(isFoldableGeneratedLine(l));
}

TEST(NodeEffects, TheCacheGivesTheSameLinesWithoutMeasuringAgain)
{
    const core::Document doc = presetDocument(kPresets[2]);
    NodeEffectCache cache;
    FakeMeasure measure;
    NodeEffectOptions options;
    options.cache = &cache;
    options.measure = &measure;
    const auto first = linesOf(runGraph(doc, u8"sparkles", options));
    EXPECT_EQ(cache.size(), 2u * 3u);
    EXPECT_EQ(linesOf(runGraph(doc, u8"sparkles", options)), first);
    EXPECT_EQ(cache.size(), 2u * 3u);
    EXPECT_EQ(first, goldenLines(kPresets[2].golden, "sparkles"));
}

namespace {

class FakeLua : public LuaNodePort {
public:
    std::expected<std::vector<std::vector<NodeValue>>, Failure> run(const Call &call) override
    {
        calls.push_back(call.rows.size());
        std::vector<std::vector<NodeValue>> out;
        for (const auto &row : call.rows)
            out.push_back({std::get<double>(row[0]) * 2});
        return out;
    }
    std::vector<std::size_t> calls;
};

constexpr std::string_view kLua = R"({"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "info", "type": "units.info"},
    {"id": "double", "type": "lua.code", "fields": {"code": "out = i * 2",
        "inputs": [{"name": "i", "type": "Number"}], "outputs": [{"name": "out", "type": "Number"}]}},
    {"id": "layer", "type": "output.emit"}],
  "wires": [{"from": "info.i", "to": "double.i"}, {"from": "syl.units", "to": "layer.units"},
            {"from": "double.out", "to": "layer.layer"}]})";

}

TEST(NodeEffects, ALuaNodeRunsOnlyWithTheUsersTrustAndOncePerLine)
{
    const core::Document doc = fixtureWith(commentLine("graph doubled", graphText(graphOf(kLua))));
    FakeMeasure measure;
    FakeLua lua;
    NodeEffectOptions options;
    options.measure = &measure;
    options.lua = &lua;
    auto untrusted = runDocumentGraph(doc, graphLineOf(doc, u8"doubled"), options);
    ASSERT_TRUE(untrusted);
    EXPECT_FALSE(untrusted->ran);
    EXPECT_TRUE(untrusted->lines.empty());
    ASSERT_EQ(untrusted->problems.size(), 1u);
    EXPECT_EQ(untrusted->problems[0].node, "double");
    EXPECT_TRUE(lua.calls.empty());
    core::Document unchanged = doc;
    EXPECT_FALSE(applyNodeEffect(unchanged, *untrusted));

    options.trustLua = true;
    const NodeEffectRun run = runGraph(doc, u8"doubled", options);
    EXPECT_EQ(lua.calls, (std::vector<std::size_t>{7, 5, 5}));
    ASSERT_EQ(run.lines.size(), 17u);
    EXPECT_EQ(run.lines[0].layer.value, 2);
    EXPECT_EQ(run.lines[1].layer.value, 4);
}

namespace {

class RecordingLua : public LuaNodePort {
public:
    std::expected<std::vector<std::vector<NodeValue>>, Failure> run(const Call &call) override
    {
        codes.push_back(call.code);
        std::vector<std::vector<NodeValue>> out;
        for (const auto &row : call.rows)
            out.push_back({std::get<double>(row[0]) + std::get<double>(row[1])});
        return out;
    }
    std::vector<std::string> codes;
};

PluginNode raiseNode(std::string code)
{
    PluginNode node;
    node.plugin = "com.example.raise";
    node.pluginName = "Raise";
    node.title = "Raise";
    node.code = std::move(code);
    node.spec.id = pluginNodeType("com.example.raise", "by");
    node.spec.category = "com.example.raise";
    node.spec.inputs = {{"i", PortType::Number}, {"by", PortType::Number}};
    node.spec.outputs = {{"out", PortType::Number}};
    node.spec.fields = {{"by", FieldKind::Number, Json(10), "Its value while no wire reaches it.", {}, std::nullopt,
                         std::nullopt}};
    return node;
}

constexpr std::string_view kRaised = R"({"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "info", "type": "units.info"},
    {"id": "raise", "type": "plugin:com.example.raise/by", "fields": {"code": "out = 0", "by": 2}},
    {"id": "layer", "type": "output.emit"}],
  "wires": [{"from": "info.i", "to": "raise.i"}, {"from": "syl.units", "to": "layer.units"},
            {"from": "raise.out", "to": "layer.layer"}]})";

struct PluginNodesFor {
    explicit PluginNodesFor(std::vector<PluginNode> nodes, std::map<std::string, std::string> unavailable = {})
    {
        setPluginNodes(std::move(nodes), std::move(unavailable));
    }
    ~PluginNodesFor() { setPluginNodes({}, {}); }
};

std::vector<std::string> problemsOf(const NodeGraph &graph)
{
    std::vector<std::string> out;
    for (const GraphProblem &p : validateGraph(graph))
        out.push_back(p.node + ": " + p.message);
    return out;
}

}

TEST(NodePlugins, APluginNodeRunsThePluginsCodeWithoutTheDocumentsTrust)
{
    const PluginNodesFor nodes({raiseNode("out = i + by")});
    const core::Document doc = fixtureWith(commentLine("graph raised", graphText(graphOf(kRaised))));
    FakeMeasure measure;
    RecordingLua lua;
    NodeEffectOptions options;
    options.measure = &measure;
    options.lua = &lua;
    const NodeEffectRun run = runGraph(doc, u8"raised", options);
    EXPECT_TRUE(run.ran);
    ASSERT_FALSE(lua.codes.empty());
    EXPECT_EQ(lua.codes.front(), "out = i + by") << "the Document's code field is ignored";
    ASSERT_EQ(run.lines.size(), 17u);
    EXPECT_EQ(run.lines[0].layer.value, 3);
}

TEST(NodePlugins, ATurnedOffMissingOrUntrustedPluginKeepsTheNodeAndWritesNothing)
{
    const NodeGraph graph = graphOf(kRaised);
    {
        const PluginNodesFor nodes({}, {{"com.example.raise", "Raise"}});
        EXPECT_EQ(problemsOf(graph), std::vector<std::string>{
                                         "raise: comes from the plugin \"Raise\", which is turned off or not trusted"});
        const core::Document doc = fixtureWith(commentLine("graph raised", graphText(graph)));
        FakeMeasure measure;
        RecordingLua lua;
        NodeEffectOptions options;
        options.measure = &measure;
        options.lua = &lua;
        auto run = runDocumentGraph(doc, graphLineOf(doc, u8"raised"), options);
        ASSERT_TRUE(run);
        EXPECT_FALSE(run->ran);
        EXPECT_TRUE(run->lines.empty());
        EXPECT_TRUE(lua.codes.empty());
        EXPECT_EQ(documentGraphs(doc).front().graph->nodes[2].type, "plugin:com.example.raise/by");
    }
    EXPECT_EQ(problemsOf(graph),
              std::vector<std::string>{"raise: comes from the plugin \"com.example.raise\", which is not installed"});
    const PluginNodesFor other({raiseNode("out = i")});
    std::string renamed(kRaised);
    renamed.replace(renamed.find("/by\""), 4, "/up\"");
    EXPECT_EQ(problemsOf(graphOf(renamed)), std::vector<std::string>{"raise: is not a node of the plugin \"Raise\""});
}

TEST(NodePlugins, ARunKeepsThePluginNodesItStartedWith)
{
    const PluginNodesFor nodes({raiseNode("out = i + by")});
    const core::Document doc = fixtureWith(commentLine("graph raised", graphText(graphOf(kRaised))));
    class ClearingLua : public RecordingLua {
    public:
        std::expected<std::vector<std::vector<NodeValue>>, Failure> run(const Call &call) override
        {
            setPluginNodes({}, {});
            return RecordingLua::run(call);
        }
    };
    ClearingLua lua;
    NodeEffectOptions options;
    options.lua = &lua;
    const NodeEffectRun cleared = runGraph(doc, u8"raised", options);
    EXPECT_TRUE(cleared.ran);
    EXPECT_EQ(cleared.lines.size(), 17u);
    EXPECT_EQ(pluginNode("plugin:com.example.raise/by"), nullptr);

    setPluginNodes({raiseNode("out = i + by")}, {});
    {
        const PluginNodesHeld held;
        setPluginNodes({}, {});
        ASSERT_NE(pluginNode("plugin:com.example.raise/by"), nullptr);
        RecordingLua plain;
        options.lua = &plain;
        const NodeEffectRun run = runGraph(doc, u8"raised", options);
        EXPECT_TRUE(run.ran);
        EXPECT_EQ(run.lines.size(), 17u);
    }
    EXPECT_EQ(pluginNode("plugin:com.example.raise/by"), nullptr);
}

TEST(NodePlugins, SyncingUnchangedNodesKeepsOneCopyOfEach)
{
    constexpr std::string_view type = "plugin:com.example.raise/by";
    const PluginNodesFor nodes({raiseNode("out = i + by")});
    const PluginNode *first = pluginNode(type);
    ASSERT_NE(first, nullptr);
    for (int sync = 0; sync < 100; ++sync)
        setPluginNodes({raiseNode("out = i + by")}, {});
    EXPECT_EQ(pluginNode(type), first);

    setPluginNodes({}, {{"com.example.raise", "Raise"}});
    setPluginNodes({raiseNode("out = i + by")}, {});
    EXPECT_EQ(pluginNode(type), first) << "turned off and on again";

    setPluginNodes({raiseNode("out = i")}, {});
    ASSERT_NE(pluginNode(type), first);
    EXPECT_EQ(pluginNode(type)->code, "out = i");
    EXPECT_EQ(first->code, "out = i + by") << "a run may still hold the old node";
}

TEST(NodePlugins, PluginNodesChangingUnderRunsNeverEndTheProgram)
{
    const PluginNodesFor nodes({});
    const core::Document doc = fixtureWith(commentLine("graph raised", graphText(graphOf(kRaised))));
    std::atomic<bool> done = false;
    std::atomic<int> unaccounted = 0;
    std::jthread runner([&] {
        for (int i = 0; i < 40; ++i) {
            FakeMeasure measure;
            RecordingLua lua;
            NodeEffectOptions options;
            options.measure = &measure;
            options.lua = &lua;
            const auto run = runDocumentGraph(doc, graphLineOf(doc, u8"raised"), options);
            if (!run || (!run->ran && run->problems.empty()))
                ++unaccounted;
        }
        done = true;
    });
    for (int i = 0; i < 4000 && !done; ++i) {
        setPluginNodes({raiseNode("out = i + by")}, {});
        setPluginNodes({}, {});
    }
    runner.join();
    EXPECT_EQ(unaccounted, 0);
}

TEST(NodePlugins, NewPluginCodeRunsAgainPastTheCache)
{
    const core::Document doc = fixtureWith(commentLine("graph raised", graphText(graphOf(kRaised))));
    FakeMeasure measure;
    RecordingLua lua;
    NodeEffectCache cache;
    NodeEffectOptions options;
    options.measure = &measure;
    options.lua = &lua;
    options.cache = &cache;
    {
        const PluginNodesFor nodes({raiseNode("out = i + by")});
        runGraph(doc, u8"raised", options);
        runGraph(doc, u8"raised", options);
    }
    const std::size_t once = lua.codes.size();
    const PluginNodesFor nodes({raiseNode("out = i + by + 1")});
    runGraph(doc, u8"raised", options);
    EXPECT_GT(lua.codes.size(), once);
    EXPECT_EQ(lua.codes.back(), "out = i + by + 1");
}

TEST(NodePlugins, APluginNodeBlocksTheExport)
{
    const PluginNodesFor nodes({raiseNode("out = i + by")});
    const auto lines = exportTemplateLines(graphOf(kRaised), u8"g");
    ASSERT_FALSE(lines.has_value());
    EXPECT_NE(std::ranges::find(lines.error(),
                                NodeEffectProblem{"raise", std::nullopt, "runs in HikariSub's Lua helper, not in the templater"}),
              lines.error().end());
}

TEST(NodeEffects, ALuaHelperThatStopsEndsTheRunAndItWritesNothing)
{
    class StoppingLua : public LuaNodePort {
    public:
        std::expected<std::vector<std::vector<NodeValue>>, Failure> run(const Call &) override
        {
            ++calls;
            return std::unexpected(Failure{"took longer than 10 seconds and was stopped", true});
        }
        int calls = 0;
    };
    const core::Document doc = fixtureWith(commentLine("graph doubled", graphText(graphOf(kLua))));
    FakeMeasure measure;
    StoppingLua lua;
    NodeEffectOptions options;
    options.measure = &measure;
    options.lua = &lua;
    options.trustLua = true;
    auto run = runDocumentGraph(doc, graphLineOf(doc, u8"doubled"), options);
    ASSERT_TRUE(run);
    EXPECT_EQ(lua.calls, 1);
    EXPECT_FALSE(run->ran);
    EXPECT_TRUE(run->lines.empty());
    ASSERT_EQ(run->problems.size(), 1u);
    EXPECT_EQ(run->problems[0].node, "double");
    EXPECT_EQ(run->problems[0].message, "took longer than 10 seconds and was stopped");
    core::Document unchanged = doc;
    EXPECT_FALSE(applyNodeEffect(unchanged, *run));
}

TEST(NodeEffects, AGroupRunsAsItsNodesWould)
{
    const NodeGraph flat = graphOf(kClassicFill);
    const NodeGraph grouped = graphOf(R"({"format": 1, "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
    {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": false}},
    {"id": "info", "type": "units.info"},
    {"id": "kf", "type": "tags.tag", "fields": {"tag": "kf"}},
    {"id": "join", "type": "text.join"},
    {"id": "time", "type": "time.retime", "fields": {"mode": "line", "start_offset": -300, "end_offset": 300}},
    {"id": "in", "type": "values.number", "fields": {"value": 300}},
    {"id": "intro", "type": "groups.group", "fields": {"graph": {"nodes": [
        {"id": "input", "type": "groups.input", "fields": {"ports": [{"name": "fade_in", "type": "Time"}]}},
        {"id": "fade", "type": "tags.fade", "fields": {"fade_out": 300}},
        {"id": "k", "type": "tags.tag", "fields": {"tag": "k", "value": 30}},
        {"id": "output", "type": "groups.output", "fields": {"ports": [{"name": "tags", "type": "Tags"}]}}],
      "wires": [{"from": "input.fade_in", "to": "fade.fade_in"}, {"from": "fade.tags", "to": "k.before"},
                {"from": "k.tags", "to": "output.tags"}]}}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "info.kdur", "to": "kf.value"}, {"from": "syl.units", "to": "join.units"},
    {"from": "kf.tags", "to": "join.tags"}, {"from": "in.value", "to": "intro.fade_in"},
    {"from": "line.units", "to": "emit.units"}, {"from": "time.start", "to": "emit.start"},
    {"from": "time.end", "to": "emit.end"}, {"from": "intro.tags", "to": "emit.tags"},
    {"from": "join.text", "to": "emit.text"}]})");
    EXPECT_TRUE(validateGraph(grouped).empty());
    const auto ports = nodePorts(grouped.nodes[7]);
    ASSERT_TRUE(ports);
    ASSERT_EQ(ports->inputs.size(), 1u);
    EXPECT_EQ(ports->inputs[0].type, PortType::Time);
    EXPECT_EQ(ports->outputs[0].name, "tags");
    const core::Document a = fixtureWith(commentLine("graph fill", graphText(flat)) + commentLine("", ""));
    const core::Document b = fixtureWith(commentLine("graph fill", graphText(grouped)) + commentLine("", ""));
    EXPECT_EQ(linesOf(runGraph(a, u8"fill")), linesOf(runGraph(b, u8"fill")));
}

namespace {

std::vector<GraphProblem> problemsOf(std::string_view json)
{
    const auto graph = parseGraph(json);
    if (!graph)
        return {graph.error()};
    return validateGraph(*graph);
}

}

TEST(NodeGraphValidation, NamesTheNodeThatIsWrong)
{
    EXPECT_TRUE(problemsOf(kSparkles).empty());
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [{"id": "a", "type": "units.nothing"}]})"),
              (std::vector<GraphProblem>{{"a", "", "has the unknown type \"units.nothing\""}}));
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [{"id": "a", "type": "values.number", "fields": {"value": "1"}},
                                                     {"id": "b", "type": "values.number", "fields": {"size": 1}}]})"),
              (std::vector<GraphProblem>{{"a", "value", "is not a number"},
                                         {"b", "size", "is not a field of values.number"}}));
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [{"id": "a", "type": "values.number"}, {"id": "a", "type": "values.text"}]})")
                  .front(),
              (GraphProblem{"a", "", "has an id another node has"}));
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [{"id": "e", "type": "output.emit"}, {"id": "t", "type": "values.text"}],
                             "wires": [{"from": "t.value", "to": "e.layer"}, {"from": "t.nothing", "to": "e.text"}]})"),
              (std::vector<GraphProblem>{{"e", "layer", "takes Number, not Text"},
                                         {"t", "nothing", "is not an output"},
                                         {"e", "units", "needs units wired in"}}));
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [{"id": "a", "type": "math.calculate"}, {"id": "b", "type": "math.calculate"}],
                             "wires": [{"from": "a.result", "to": "b.a"}, {"from": "b.result", "to": "a.a"}]})")
                  .front()
                  .message,
              "is wired into a loop");
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"}, {"id": "twice", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "e", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "twice.units"}, {"from": "syl.units", "to": "e.units"},
                {"from": "twice.j", "to": "e.layer"}]})"),
              (std::vector<GraphProblem>{{"e", "layer", "reads twice.j outside its units"}}));
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [{"id": "n", "type": "values.number"}]})"),
              (std::vector<GraphProblem>{{"", "", "the graph has no Emit node, so it writes no Line"}}));
    EXPECT_EQ(problemsOf(R"({"format": 2, "nodes": []})").front().message,
              "the graph needs a newer HikariSub (graph format 2)");
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [{"id": "g", "type": "groups.group", "fields": {"graph": {
        "nodes": [{"id": "x", "type": "math.calculate", "fields": {"op": "cube"}}]}}}]})"),
              (std::vector<GraphProblem>{{"g/x", "op", "is not one of its choices"}}));
    EXPECT_EQ(problemsOf(R"({"format": 1, "nodes": [{"id": "c", "type": "values.choose",
        "fields": {"type": "colour", "values": ["#FFFFFF", "white"]}}]})")
                  .front(),
              (GraphProblem{"c", "values", "holds a value that is not of its type"}));
}

TEST(NodeGraphFormat, ItsJsonRoundTripsInAGraphLine)
{
    NodeGraph graph = graphOf(kBounce);
    graph.nodes[0].at = std::pair{12.5, -3.0};
    graph.allStyles = true;
    const core::LineRecord line = graphLine(u8"bounce", u8"Romaji", graph);
    EXPECT_EQ(graphNameOf(line), u8"bounce");
    EXPECT_TRUE(line.comment);
    const auto back = parseGraph(narrow(line.text));
    ASSERT_TRUE(back);
    EXPECT_EQ(graphJson(*back), graphJson(graph));
    EXPECT_TRUE(isGraphName(u8"Sparkle 2"));
    for (const char8_t *bad : {u8"", u8" lead", u8"a,b", u8"my karaoke", u8"Karaoke fill", u8"a/b", u8"end."})
        EXPECT_FALSE(isGraphName(bad)) << narrow(bad);
}

TEST(NodeGraphFormat, LineReferencesRoundTripAndFindTheirLinesByTimesStyleAndText)
{
    const auto lineAt = [](std::uint64_t id, std::int64_t start, std::u8string style, std::u8string text) {
        core::LineRecord l;
        l.id = core::LineId{id};
        l.start.value = core::DocumentTime(start * 1000);
        l.end.value = core::DocumentTime((start + 2000) * 1000);
        l.style = std::move(style);
        l.text = std::move(text);
        return l;
    };
    const core::LineRecord sign = lineAt(1, 62340, u8"Sign", u8"Exit");
    EXPECT_EQ(lineRef(sign), (GraphLineRef{"0:01:02.34", "0:01:04.34", "Sign", lineRef(sign).text}));
    EXPECT_EQ(lineRef(sign).text->size(), 16U);
    EXPECT_NE(lineRef(sign).text, lineRef(lineAt(1, 62340, u8"Sign", u8"Exit.")).text);

    NodeGraph graph = graphOf(kBounce);
    graph.sources = {lineRef(sign), GraphLineRef{"0:00:01.00", {}, "Sign", {}}};
    graph.skip = {GraphLineRef{"0:00:05.00", "0:00:07.00", "Romaji", "0123456789abcdef"}};
    const auto back = parseGraph(graphText(graph));
    ASSERT_TRUE(back);
    EXPECT_EQ(back->sources, graph.sources);
    EXPECT_EQ(back->skip, graph.skip);
    EXPECT_EQ(graphJson(graphOf(kBounce)).find("sources"), nullptr);
    EXPECT_FALSE(parseGraph(R"({"format": 1, "nodes": [], "sources": [{"start": "0:00:01.00", "line": 3}]})"));
    EXPECT_FALSE(parseGraph(R"({"format": 1, "nodes": [], "skip": [{"start": 100}]})"));

    const core::LineRecord edited = lineAt(2, 1000, u8"Sign", u8"Now edited");
    const core::LineRecord exact = lineAt(3, 1000, u8"Sign", u8"Kept");
    const core::LineRecord other = lineAt(4, 1000, u8"Romaji", u8"Kept");
    const std::vector<const core::LineRecord *> candidates{&edited, &exact, &other, &sign};
    const GraphLineRef kept = lineRef(exact);
    GraphLineRef wasEdited = lineRef(edited);
    wasEdited.text = lineRef(lineAt(2, 1000, u8"Sign", u8"Before the edit")).text;
    const GraphLineRef gone{"0:09:00.00", "0:09:02.00", "Sign", "0123456789abcdef"};
    const ResolvedLineRefs found = resolveLineRefs(candidates, {wasEdited, kept, gone});
    EXPECT_EQ(found.lines, (std::vector<core::LineId>{core::LineId{2}, core::LineId{3}}));
    EXPECT_EQ(found.missing, 1U);
}

TEST(NodeGraphLibrary, KeepsTheUsersGraphsAsFiles)
{
    const auto folder = std::filesystem::temp_directory_path() / ("hikari-ne1-" + std::to_string(std::random_device{}()));
    const NodeGraphLibrary library(folder / std::string(kNodeGraphFolder));
    EXPECT_TRUE(library.names().empty());
    EXPECT_FALSE(library.load(u8"fill"));
    ASSERT_TRUE(library.save(u8"fill", graphOf(kClassicFill)));
    ASSERT_TRUE(library.save(u8"bounce", graphOf(kBounce)));
    EXPECT_FALSE(library.save(u8"a/b", graphOf(kBounce)));
    EXPECT_EQ(library.names(), (std::vector<std::u8string>{u8"bounce", u8"fill"}));
    ASSERT_TRUE(library.save(u8"fill", graphOf(kPalette)));
    const auto fill = library.load(u8"fill");
    ASSERT_TRUE(fill);
    EXPECT_EQ(graphJson(*fill), graphJson(graphOf(kPalette)));
    EXPECT_TRUE(library.remove(u8"bounce"));
    EXPECT_FALSE(library.remove(u8"bounce"));
    EXPECT_EQ(library.names(), (std::vector<std::u8string>{u8"fill"}));
    std::filesystem::remove_all(folder);
}

TEST(NodeGraphLibrary, RenamesAndMovesGraphsBetweenTiers)
{
    const auto root = std::filesystem::temp_directory_path() / ("hikari-ne2-" + std::to_string(std::random_device{}()));
    const NodeGraphLibrary yours(root / "user" / std::string(kNodeGraphFolder));
    const NodeGraphLibrary project(projectNodeGraphFolder(root / "show"));
    EXPECT_EQ(projectNodeGraphFolder(root / "show"), root / "show" / ".hikari" / "node-effects");
    ASSERT_TRUE(yours.save(u8"fill", graphOf(kClassicFill)));
    ASSERT_TRUE(yours.save(u8"bounce", graphOf(kBounce)));
    EXPECT_TRUE(yours.contains(u8"fill"));
    EXPECT_FALSE(yours.contains(u8"wave"));

    EXPECT_FALSE(yours.rename(u8"fill", u8"bounce"));
    EXPECT_FALSE(yours.rename(u8"fill", u8"a/b"));
    EXPECT_FALSE(yours.rename(u8"wave", u8"surf"));
    ASSERT_TRUE(yours.rename(u8"fill", u8"Romaji fill"));
    EXPECT_EQ(yours.names(), (std::vector<std::u8string>{u8"Romaji fill", u8"bounce"}));

    ASSERT_TRUE(yours.moveTo(u8"bounce", project));
    EXPECT_EQ(yours.names(), (std::vector<std::u8string>{u8"Romaji fill"}));
    EXPECT_EQ(project.names(), (std::vector<std::u8string>{u8"bounce"}));
    const auto moved = project.load(u8"bounce");
    ASSERT_TRUE(moved);
    EXPECT_EQ(graphJson(*moved), graphJson(graphOf(kBounce)));

    ASSERT_TRUE(yours.save(u8"bounce", graphOf(kPalette)));
    EXPECT_FALSE(yours.moveTo(u8"bounce", project));
    EXPECT_TRUE(yours.contains(u8"bounce"));
    std::filesystem::remove_all(root);
}

TEST(NodeGraphLibrary, APluginsGraphFileReadsAsTheLibraryReadsOne)
{
    const auto check = [](std::string_view text) { return graphProblem(std::as_bytes(std::span(text))); };
    EXPECT_EQ(check(graphJson(graphOf(kClassicFill)).dump()), std::nullopt);
    EXPECT_EQ(check("[]"), "isn\xE2\x80\x99t a node-effect graph: the graph is not a JSON object");
}

TEST(NodeCatalogue, EveryNodeHasAValidFieldSchemaAndUniqueId)
{
    const std::set<std::string> kFromTheUnit = {"output.emit.start", "output.emit.end", "output.emit.text",
                                                "output.build.text", "text.join.text", "drawings.text.text"};
    std::set<std::string> ids;
    for (const NodeSpec &spec : nodeCatalogue()) {
        EXPECT_TRUE(ids.insert(spec.id).second) << spec.id;
        EXPECT_EQ(spec.id.substr(0, spec.id.find('.')), spec.category) << spec.id;
        const Json schema = nodeFieldsSchema(spec);
        for (const FieldSpec &f : spec.fields)
            EXPECT_NE(schema.find("properties")->find(f.name), nullptr) << spec.id << "." << f.name;
        for (const PortSpec &in : spec.inputs)
            if (in.type != PortType::Units && in.type != PortType::Tags && in.type != PortType::Drawing &&
                !kFromTheUnit.contains(spec.id + "." + in.name))
                EXPECT_NE(fieldSpec(spec, in.name), nullptr) << spec.id << " has no constant for " << in.name;
    }
    EXPECT_GE(ids.size(), 20u);
}

namespace {

std::vector<std::string> runOn(std::string_view graphJson, NodeEffectOptions options = {})
{
    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(graphJson))));
    return linesOf(runGraph(doc, u8"g", options));
}

std::vector<double> numbersAfter(const std::string &line, std::string_view tag)
{
    std::vector<double> out;
    const auto at = line.find(std::string(tag) + "(");
    if (at == std::string::npos)
        return out;
    std::istringstream in(line.substr(at + tag.size() + 1));
    for (double v; in >> v;) {
        out.push_back(v);
        if (in.peek() != ',')
            break;
        in.ignore();
    }
    return out;
}

std::string between(const std::string &line, std::string_view from, char to)
{
    const auto at = line.find(from);
    if (at == std::string::npos)
        return {};
    const auto start = at + from.size();
    return line.substr(start, line.find_first_of(std::string(1, to) + "\\}", start) - start);
}

constexpr std::string_view kStrips = R"({"format": 1, "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
    {"id": "strip", "type": "units.clip_gradient", "fields": {"strips": 4, "colours": ["#FF0000", "#0000FF"], "padding": 2}},
    {"id": "c", "type": "tags.tag", "fields": {"tag": "1c"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "line.units", "to": "strip.units"}, {"from": "strip.clip", "to": "c.before"},
    {"from": "strip.colour", "to": "c.colour"}, {"from": "strip.units", "to": "emit.units"},
    {"from": "c.tags", "to": "emit.tags"}]})";

}

TEST(NodeEffectsClipGradient, SplitsEachUnitIntoStripsThatShareTheirEdges)
{
    const auto lines = runOn(kStrips);
    ASSERT_EQ(lines.size(), 3u * 4u);
    for (std::size_t first = 0; first < lines.size(); first += 4) {
        std::vector<std::vector<double>> clips;
        for (std::size_t k = 0; k < 4; ++k) {
            clips.push_back(numbersAfter(lines[first + k], "\\clip"));
            ASSERT_EQ(clips.back().size(), 4u) << lines[first + k];
            for (const double v : clips.back())
                EXPECT_EQ(v, std::floor(v)) << lines[first + k];
            EXPECT_LT(clips.back()[0], clips.back()[2]);
            EXPECT_EQ(clips.back()[1], clips.front()[1]);
            EXPECT_EQ(clips.back()[3], clips.front()[3]);
            if (k > 0)
                EXPECT_EQ(clips[k - 1][2], clips[k][0]);
        }
        EXPECT_EQ(between(lines[first], "\\1c", '\\'), "&H0000FF&");
        EXPECT_EQ(between(lines[first + 1], "\\1c", '\\'), "&H5500AA&");
        EXPECT_EQ(between(lines[first + 3], "\\1c", '\\'), "&HFF0000&");
    }
}

TEST(NodeEffectsClipGradient, StacksStripsDownAndPadsTheBox)
{
    std::string down(kStrips);
    down.replace(down.find("\"strips\": 4"), 11, "\"strips\": 2, \"direction\": \"down\"");
    std::string unpadded(kStrips);
    unpadded.replace(unpadded.find(", \"padding\": 2"), 14, "");
    const auto stacked = runOn(down), plain = runOn(unpadded), padded = runOn(kStrips);
    ASSERT_EQ(stacked.size(), 3u * 2u);
    const auto a = numbersAfter(stacked[0], "\\clip"), b = numbersAfter(stacked[1], "\\clip");
    EXPECT_EQ(a[3], b[1]);
    EXPECT_EQ(a[0], b[0]);
    EXPECT_EQ(a[2], b[2]);
    const auto p = numbersAfter(padded[0], "\\clip"), q = numbersAfter(plain[0], "\\clip");
    EXPECT_LE(p[0], q[0] - 2);
    EXPECT_LE(p[1], q[1] - 2);
}

namespace {

std::string arrayGraph(std::string_view fields, bool withPath = false)
{
    return std::string(R"({"format": 1, "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
    {"id": "copy", "type": "units.array", "fields": )") +
           std::string(fields) + R"(},
    {"id": "path", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 100 0 100 50"}},
    {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
    {"id": "frz", "type": "tags.tag", "fields": {"tag": "frz"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "line.units", "to": "copy.units"}, )" +
           std::string(withPath ? R"({"from": "path.drawing", "to": "copy.path"}, )" : "") +
           R"({"from": "copy.offset", "to": "pos.point"}, {"from": "pos.tags", "to": "frz.before"},
    {"from": "copy.angle", "to": "frz.value"}, {"from": "copy.units", "to": "emit.units"},
    {"from": "frz.tags", "to": "emit.tags"}]})";
}

std::vector<std::string> placesOfFirstLine(const std::vector<std::string> &lines, std::size_t count)
{
    std::vector<std::string> out;
    for (std::size_t k = 0; k < count && k < lines.size(); ++k)
        out.push_back(between(lines[k], "\\pos(", ')') + " " + between(lines[k], "\\frz", '\\'));
    return out;
}

}

TEST(NodeEffectsArray, CopiesOnAGridACircleAndAlongAPath)
{
    const auto grid = runOn(arrayGraph(R"({"shape": "grid", "columns": 3, "rows": 2, "spacing": [10, 20]})"));
    ASSERT_EQ(grid.size(), 3u * 6u);
    EXPECT_EQ(placesOfFirstLine(grid, 6), (std::vector<std::string>{"-10,-10 0", "0,-10 0", "10,-10 0", "-10,10 0",
                                                                     "0,10 0", "10,10 0"}));
    const auto circle = runOn(arrayGraph(R"({"shape": "circle", "count": 4, "radius": 10, "start_angle": 0})"));
    ASSERT_EQ(circle.size(), 3u * 4u);
    EXPECT_EQ(placesOfFirstLine(circle, 4),
              (std::vector<std::string>{"10,0 0", "0,-10 90", "-10,0 180", "0,10 270"}));
    const auto path = runOn(arrayGraph(R"({"shape": "path", "count": 4})", true));
    ASSERT_EQ(path.size(), 3u * 4u);
    EXPECT_EQ(placesOfFirstLine(path, 4),
              (std::vector<std::string>{"0,0 0", "50,0 0", "100,0 0", "100,50 -90"}));
}

TEST(NodeEffectsArray, APathNeedsADrawingOfLineAndCurveCommands)
{
    const auto problems = validateGraph(graphOf(arrayGraph(R"({"shape": "path"})")));
    EXPECT_EQ(problems, (std::vector<GraphProblem>{{"copy", "path", "needs a drawing wired in for a path"}}));
    std::string spline = arrayGraph(R"({"shape": "path"})", true);
    spline.replace(spline.find("m 0 0 l 100 0 100 50"), 20, "m 0 0 s 10 0 10 10 0 10");
    static FakeMeasure measure;
    NodeEffectOptions options;
    options.measure = &measure;
    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(spline))));
    const auto run = runDocumentGraph(doc, graphLineOf(doc, u8"g"), options);
    ASSERT_TRUE(run);
    EXPECT_TRUE(run->lines.empty());
    ASSERT_FALSE(run->problems.empty());
    EXPECT_EQ(run->problems.front().message, "uses a path command other than m, n, l and b");
}

namespace {

std::string particleGraph(std::int64_t seed, std::string_view area)
{
    return R"({"format": 1, "seed": )" + std::to_string(seed) + R"(, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "spark", "type": "units.particles", "fields": {"count": 5, "width": 40, "height": 20, "area": ")" +
           std::string(area) + R"("}},
    {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
    {"id": "fade", "type": "tags.tag", "fields": {"tag": "alpha"}},
    {"id": "scale", "type": "math.calculate", "fields": {"op": "multiply", "b": 255}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "syl.units", "to": "spark.units"}, {"from": "spark.offset", "to": "pos.point"},
    {"from": "pos.tags", "to": "fade.before"}, {"from": "spark.random", "to": "scale.a"},
    {"from": "scale.result", "to": "fade.alpha"}, {"from": "spark.units", "to": "emit.units"},
    {"from": "fade.tags", "to": "emit.tags"}]})";
}

}

TEST(NodeEffectsParticles, SpreadWithinTheirAreaFromTheSeedAlone)
{
    NodeEffectOptions one, many;
    one.threads = 1;
    many.threads = 4;
    const auto a = runOn(particleGraph(3, "rectangle"), one);
    ASSERT_EQ(a.size(), 17u * 5u);
    EXPECT_EQ(a, runOn(particleGraph(3, "rectangle"), many));
    EXPECT_NE(a, runOn(particleGraph(4, "rectangle"), one));
    std::set<std::string> places;
    for (const std::string &line : a) {
        const auto p = numbersAfter(line, "\\pos");
        ASSERT_EQ(p.size(), 2u) << line;
        EXPECT_LE(std::fabs(p[0]), 20) << line;
        EXPECT_LE(std::fabs(p[1]), 10) << line;
        places.insert(between(line, "\\pos(", ')'));
    }
    EXPECT_GT(places.size(), a.size() / 2);
    for (const std::string &line : runOn(particleGraph(3, "ellipse"), one)) {
        const auto p = numbersAfter(line, "\\pos");
        ASSERT_EQ(p.size(), 2u) << line;
        EXPECT_LE((p[0] / 20) * (p[0] / 20) + (p[1] / 10) * (p[1] / 10), 1.0 + 1e-6) << line;
    }
}

TEST(NodeEffectsParticles, TheirValuesAreReadOnlyInsideTheirUnits)
{
    std::string outside = particleGraph(0, "rectangle");
    const std::string_view inside = R"({"from": "spark.units", "to": "emit.units"})";
    outside.replace(outside.find(inside), inside.size(), R"({"from": "syl.units", "to": "emit.units"})");
    EXPECT_EQ(validateGraph(graphOf(outside)),
              (std::vector<GraphProblem>{{"pos", "point", "reads spark.offset outside its units"},
                                         {"scale", "a", "reads spark.random outside its units"}}));
}

namespace {

constexpr int kAudioRate = 25600;

DisplayAudio loudAudio(int fromMs, int toMs, bool finished = true)
{
    DisplayAudio audio(kAudioRate, std::int64_t(kAudioRate) * 15);
    std::vector<std::int16_t> samples(std::size_t(kAudioRate) * 15, 0);
    for (std::size_t i = std::size_t(fromMs) * kAudioRate / 1000; i < std::size_t(toMs) * kAudioRate / 1000; ++i)
        samples[i] = 16384;
    audio.appendFrames(samples.data(), std::int64_t(samples.size()), 1);
    if (finished)
        audio.finish();
    return audio;
}

std::string peakGraph(std::string_view fields = "{}")
{
    return R"({"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "peak", "type": "audio.peaks", "fields": )" +
           std::string(fields) + R"(},
    {"id": "blur", "type": "tags.tag", "fields": {"tag": "blur"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "syl.units", "to": "emit.units"}, {"from": "peak.level", "to": "blur.value"},
    {"from": "blur.tags", "to": "emit.tags"}]})";
}

std::vector<std::string> blursOfFirstLine(const std::vector<std::string> &lines)
{
    std::vector<std::string> out;
    for (std::size_t k = 0; k < 7 && k < lines.size(); ++k)
        out.push_back(between(lines[k], "\\blur", '\\'));
    return out;
}

NodeEffectRun peakRun(const std::string &graph, NodeEffectOptions options)
{
    static FakeMeasure measure;
    options.measure = &measure;
    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(graph))));
    auto run = runDocumentGraph(doc, graphLineOf(doc, u8"g"), options);
    EXPECT_TRUE(run);
    return run ? std::move(*run) : NodeEffectRun{};
}

}

TEST(NodeEffectsAudioPeaks, GivesTheLevelOverEachUnitsSpan)
{
    const DisplayAudio audio = loudAudio(1000, 1400);
    NodeEffectOptions options;
    options.audio = &audio;
    const auto lines = runOn(peakGraph(), options);
    ASSERT_EQ(lines.size(), 17u);
    EXPECT_EQ(blursOfFirstLine(lines), (std::vector<std::string>{"0.5", "0", "0", "0", "0", "0", "0"}));
    EXPECT_EQ(blursOfFirstLine(runOn(peakGraph(R"({"start": 1100, "end": 1200})"), options)),
              (std::vector<std::string>(7, "0.5")));
    const DisplayAudio loading = loudAudio(1000, 1400, false);
    options.audio = &loading;
    EXPECT_EQ(blursOfFirstLine(runOn(peakGraph(), options)), blursOfFirstLine(lines));
}

TEST(NodeEffectsAudioPeaks, AnchorReadsStartMiddleEndAndSmoothingAveragesTheWindow)
{
    const DisplayAudio early = loudAudio(1000, 1100);
    NodeEffectOptions options;
    options.audio = &early;
    EXPECT_EQ(blursOfFirstLine(runOn(peakGraph(R"({"anchor": "span"})"), options)).front(), "0.5");
    EXPECT_EQ(blursOfFirstLine(runOn(peakGraph(R"({"anchor": "start"})"), options)).front(), "0.5");
    EXPECT_EQ(blursOfFirstLine(runOn(peakGraph(R"({"anchor": "middle"})"), options)).front(), "0");
    EXPECT_EQ(blursOfFirstLine(runOn(peakGraph(R"({"anchor": "end"})"), options)).front(), "0");

    const DisplayAudio spike = loudAudio(1190, 1210);
    options.audio = &spike;
    const auto numOf = [](const std::string &s) { return std::stod(s); };
    const double sharpMid = numOf(blursOfFirstLine(runOn(peakGraph(R"({"anchor": "middle", "smoothing": 0})"), options)).front());
    const double smoothMid = numOf(blursOfFirstLine(runOn(peakGraph(R"({"anchor": "middle", "smoothing": 100})"), options)).front());
    EXPECT_DOUBLE_EQ(sharpMid, 0.5);
    EXPECT_GT(smoothMid, 0.0);
    EXPECT_LT(smoothMid, 0.25);

    const double sharpSpan =
        numOf(blursOfFirstLine(runOn(peakGraph(R"({"start": 1190, "end": 1210, "anchor": "span", "smoothing": 0})"), options)).front());
    const double smoothSpan =
        numOf(blursOfFirstLine(runOn(peakGraph(R"({"start": 1190, "end": 1210, "anchor": "span", "smoothing": 200})"), options)).front());
    EXPECT_DOUBLE_EQ(sharpSpan, 0.5);
    EXPECT_GT(smoothSpan, 0.0);
    EXPECT_LT(smoothSpan, 0.25);
    EXPECT_FALSE(exportTemplateLines(graphOf(peakGraph(R"({"anchor": "middle", "smoothing": 80})")), u8"g").has_value());
}

TEST(NodeEffectsAudioPeaks, WithoutAudioTheGraphShowsAProblemAndItGivesZero)
{
    const NodeEffectRun none = peakRun(peakGraph(), {});
    ASSERT_FALSE(none.problems.empty());
    EXPECT_EQ(none.problems.front().node, "peak");
    EXPECT_EQ(none.problems.front().message, "No audio to read, so the levels are 0.");
    ASSERT_EQ(none.lines.size(), 17u);
    EXPECT_EQ(blursOfFirstLine(linesOf(none)), (std::vector<std::string>(7, "0")));
    NodeEffectOptions opening;
    opening.audio = nullptr;
    const NodeEffectRun waiting = peakRun(peakGraph(), opening);
    ASSERT_FALSE(waiting.problems.empty());
    EXPECT_EQ(waiting.problems.front().message, "waits for the audio to open, so it gives 0");
}

TEST(NodeEffectsAudioPeaks, TheCacheKeepsLinesOnlyForTheSameAudio)
{
    const DisplayAudio early = loudAudio(1000, 1400), late = loudAudio(1400, 1750);
    NodeEffectCache cache;
    NodeEffectOptions options;
    options.cache = &cache;
    options.audio = &early;
    const auto first = blursOfFirstLine(runOn(peakGraph(), options));
    options.audio = &late;
    EXPECT_EQ(blursOfFirstLine(runOn(peakGraph(), options)),
              (std::vector<std::string>{"0", "0.5", "0", "0", "0", "0", "0"}));
    options.audio = &early;
    EXPECT_EQ(blursOfFirstLine(runOn(peakGraph(), options)), first);
}

namespace {

std::string whole(double v)
{
    return std::to_string(static_cast<int>(v));
}

// Each character a 10 × size block, a gap of 2 after it.
class BlockGlyphs final : public shape::GlyphOutlinePort {
public:
    std::optional<shape::TextOutline> outline(const shape::GlyphStyle &style, std::string_view utf8) override
    {
        if (style.family == "Missing")
            return std::nullopt;
        {
            std::scoped_lock lock(m_mutex);
            m_styles.push_back(style);
        }
        shape::TextOutline out;
        for (std::size_t i = 0; i < utf8.size(); ++i) {
            const double x = 12.0 * static_cast<double>(i);
            out.drawing += (out.drawing.empty() ? "" : " ") + std::string("m ") + whole(x) + " 0 l " +
                           whole(x + 10) + " 0 " + whole(x + 10) + " " + whole(style.size) + " " +
                           whole(x) + " " + whole(style.size);
        }
        out.width = 12.0 * static_cast<double>(utf8.size());
        out.height = out.ascent = style.size;
        return out;
    }
    std::vector<shape::GlyphStyle> styles()
    {
        std::scoped_lock lock(m_mutex);
        return m_styles;
    }

private:
    std::mutex m_mutex;
    std::vector<shape::GlyphStyle> m_styles;
};

}

TEST(NodeEffectExamples, EachShowsItsNodeAndRunsTheSameEveryTime)
{
    const std::map<std::string_view, std::string_view> nodeOf = {{"gradient-strips", "units.clip_gradient"},
                                                                 {"ring-of-copies", "units.array"},
                                                                 {"particle-burst", "units.particles"},
                                                                 {"audio-pulse", "audio.peaks"},
                                                                 {"highlight-flashes", "units.highlights"},
                                                                 {"paint-and-cloud", "units.inline_fx"},
                                                                 {"text-outlines", "drawings.text"},
                                                                 {"striped-letters", "drawings.combine"}};
    const DisplayAudio audio = loudAudio(1000, 1400);
    BlockGlyphs glyphs;
    std::set<std::string_view> seen;
    for (const NodeGraphPreset &p : nodeGraphPresets()) {
        if (p.example.empty())
            continue;
        seen.insert(p.example);
        const NodeGraph graph = graphOf(p.graph);
        EXPECT_TRUE(validateGraph(graph).empty()) << p.example;
        ASSERT_TRUE(nodeOf.contains(p.example)) << p.example;
        EXPECT_TRUE(std::ranges::any_of(graph.nodes, [&](const GraphNode &n) { return n.type == nodeOf.at(p.example); }))
            << p.example;
        NodeEffectOptions one, many;
        one.threads = 1;
        many.threads = 8;
        one.audio = many.audio = &audio;
        one.glyphs = many.glyphs = &glyphs;
        const auto lines = runOn(p.graph, one);
        EXPECT_FALSE(lines.empty()) << p.example;
        EXPECT_EQ(lines, runOn(p.graph, many)) << p.example;
        EXPECT_EQ(lines, runOn(p.graph, one)) << p.example;
    }
    EXPECT_EQ(seen.size(), nodeOf.size());
}

namespace {

std::vector<std::string> runOnKaraoke(std::string_view graphJson, std::string_view karaoke,
                                      std::string_view times = "0:00:01.00,0:00:04.00")
{
    std::string fixture = readFile(HIKARI_KARAOKE_PRESET_FIXTURES "/fixture.ass");
    fixture.erase(fixture.find("Dialogue: "));
    fixture += commentLine("graph g", graphText(graphOf(graphJson)));
    fixture += "Dialogue: 0," + std::string(times) + ",Romaji,,0,0,0,," + std::string(karaoke) + "\n";
    return linesOf(runGraph(load(fixture), u8"g"));
}

std::string highlightsGraph(std::string_view unit, bool skipBlank)
{
    return R"({"format": 1, "nodes": [
        {"id": "units", "type": "units.for_each", "fields": {"unit": ")" + std::string(unit) + R"("}},
        {"id": "hl", "type": "units.highlights", "fields": {"skip_blank": )" + (skipBlank ? "true" : "false") + R"(}},
        {"id": "info", "type": "units.info"},
        {"id": "time", "type": "time.retime", "fields": {"mode": "syl"}},
        {"id": "index", "type": "tags.tag", "fields": {"tag": "fsp"}},
        {"id": "count", "type": "tags.tag", "fields": {"tag": "fs"}},
        {"id": "k", "type": "tags.tag", "fields": {"tag": "k"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "units.units", "to": "hl.units"}, {"from": "hl.index", "to": "index.value"},
        {"from": "index.tags", "to": "count.before"}, {"from": "hl.count", "to": "count.value"},
        {"from": "count.tags", "to": "k.before"}, {"from": "info.kdur", "to": "k.value"},
        {"from": "hl.units", "to": "emit.units"}, {"from": "k.tags", "to": "emit.tags"},
        {"from": "time.start", "to": "emit.start"}, {"from": "time.end", "to": "emit.end"}]})";
}

std::string inlineFxGraph(std::string_view unit, std::string_view fx)
{
    return R"({"format": 1, "nodes": [
        {"id": "units", "type": "units.for_each", "fields": {"unit": ")" + std::string(unit) + R"("}},
        {"id": "fx", "type": "units.inline_fx", "fields": {"fx": ")" + std::string(fx) + R"("}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "units.units", "to": "fx.units"}, {"from": "fx.units", "to": "emit.units"}]})";
}

std::vector<std::string> textsOf(const std::vector<std::string> &lines)
{
    std::vector<std::string> out;
    for (const std::string &line : lines)
        out.push_back(line.substr(line.find(",fx g,") + 6));
    return out;
}

}

TEST(NodeEffectsUntaggedLine, RetimeSylKeepsTheLinesStart)
{
    constexpr std::string_view graph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "time", "type": "time.retime", "fields": {"mode": "syl"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "time.start", "to": "emit.start"},
                {"from": "time.end", "to": "emit.end"}]})";
    EXPECT_EQ(runOnKaraoke(graph, "no tags", "0:00:06.31,0:00:09.31"),
              std::vector<std::string>{"Dialogue: 0,0:00:06.31,0:00:09.31,Romaji,,0,0,0,fx g,no tags"});
}

TEST(NodeEffectsUntaggedLine, FallingLettersColourTheWholeLine)
{
    const auto lines = runOnKaraoke(kFallingLetters, "ab", "0:00:06.31,0:00:09.31");
    ASSERT_EQ(lines.size(), 2u);
    for (const std::string &line : lines)
        EXPECT_NE(line.find(R"(\t(800,3800,\1c&H90E0A0&))"), std::string::npos) << line;
}

TEST(NodeEffectsHighlights, GiveEachSyllableOncePerHighlightWithItsTimes)
{
    constexpr std::string_view karaoke = R"({\k20}ha{\k30}#{\k0}#{\k10}na)";
    EXPECT_EQ(runOnKaraoke(highlightsGraph("syl", true), karaoke),
              (std::vector<std::string>{
                  R"(Dialogue: 0,0:00:01.00,0:00:01.20,Romaji,,0,0,0,fx g,{\fsp1\fs3\k20}ha)",
                  R"(Dialogue: 0,0:00:01.20,0:00:01.50,Romaji,,0,0,0,fx g,{\fsp2\fs3\k30}ha)",
                  R"(Dialogue: 0,0:00:01.50,0:00:01.60,Romaji,,0,0,0,fx g,{\fsp1\fs1\k10}na)",
              }));
    const auto all = runOnKaraoke(highlightsGraph("syl", false), karaoke);
    ASSERT_EQ(all.size(), 4u);
    EXPECT_EQ(all[2], R"(Dialogue: 0,0:00:01.50,0:00:01.50,Romaji,,0,0,0,fx g,{\fsp3\fs3\k0}ha)");
}

TEST(NodeEffectsHighlights, GiveCharactersEachHighlightAndFuriganaAndLinesTheirOwn)
{
    EXPECT_EQ(textsOf(runOnKaraoke(highlightsGraph("char", true), R"({\k20}ab{\k30}#)")),
              (std::vector<std::string>{R"({\fsp1\fs2\k20}a)", R"({\fsp2\fs2\k30}a)", R"({\fsp1\fs2\k20}b)",
                                        R"({\fsp2\fs2\k30}b)"}));
    const auto furi = runOnKaraoke(highlightsGraph("furi", true), R"({\k20}空|そ{\k30}#|ら)");
    ASSERT_EQ(furi.size(), 2u);
    EXPECT_NE(furi[0].find(R"(0:00:01.00,0:00:01.20,Romaji-furigana,,0,0,0,fx g,{\fsp1\fs1\k20}そ)"),
              std::string::npos)
        << furi[0];
    EXPECT_NE(furi[1].find(R"(0:00:01.20,0:00:01.50,Romaji-furigana,,0,0,0,fx g,{\fsp1\fs1\k30}ら)"),
              std::string::npos)
        << furi[1];
    const auto line = runOnKaraoke(highlightsGraph("line", true), R"({\k20}ha{\k30}#)");
    ASSERT_EQ(line.size(), 1u);
    EXPECT_NE(line[0].find(R"(0:00:01.00,0:00:04.00,Romaji,,0,0,0,fx g,{\fsp1\fs1\k300}ha)"), std::string::npos)
        << line[0];
}

TEST(NodeEffectsInlineFx, KeepsTheUnitsWhoseInlineFxIsTheName)
{
    constexpr std::string_view karaoke = R"({\k10}a{\k10\-paint}b{\k10}c{\k10\-cloud}d{\k10}e)";
    EXPECT_EQ(textsOf(runOnKaraoke(inlineFxGraph("syl", "paint"), karaoke)), (std::vector<std::string>{"b", "c"}));
    EXPECT_EQ(textsOf(runOnKaraoke(inlineFxGraph("syl", "cloud"), karaoke)), (std::vector<std::string>{"d", "e"}));
    EXPECT_EQ(textsOf(runOnKaraoke(inlineFxGraph("syl", ""), karaoke)), (std::vector<std::string>{"a"}));
    EXPECT_TRUE(runOnKaraoke(inlineFxGraph("syl", "pain"), karaoke).empty());
    EXPECT_EQ(textsOf(runOnKaraoke(inlineFxGraph("char", "paint"), R"({\k10}ab{\k10\-paint}cd)")),
              (std::vector<std::string>{"c", "d"}));
    EXPECT_EQ(textsOf(runOnKaraoke(inlineFxGraph("furi", "paint"), R"({\k10}空|そ{\k10\-paint}見|み)")),
              (std::vector<std::string>{"み"}));
    EXPECT_EQ(runOnKaraoke(inlineFxGraph("line", ""), karaoke).size(), 1u);
    EXPECT_TRUE(runOnKaraoke(inlineFxGraph("line", "paint"), karaoke).empty());
}

std::string_view exampleGraph(std::string_view example)
{
    for (const NodeGraphPreset &p : nodeGraphPresets())
        if (p.example == example)
            return p.graph;
    ADD_FAILURE() << "no example " << example;
    return {};
}

namespace {

constexpr std::string_view kTextDrawing = R"({"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "glyphs", "type": "drawings.text"},
    {"id": "wide", "type": "tags.tag", "fields": {"tag": "fsp"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "syl.units", "to": "emit.units"}, {"from": "glyphs.width", "to": "wide.value"},
    {"from": "wide.tags", "to": "emit.tags"}, {"from": "glyphs.drawing", "to": "emit.drawing"}]})";

std::string combineGraph(std::string_view op, std::string_view b, int bScale)
{
    return R"({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "a", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 10 0 10 10 0 10"}},
        {"id": "b", "type": "drawings.shape", "fields": {"shape": ")" + std::string(b) + R"(", "scale": )" +
           std::to_string(bScale) + R"(}},
        {"id": "both", "type": "drawings.combine", "fields": {"op": ")" + std::string(op) + R"("}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "emit.units"}, {"from": "a.drawing", "to": "both.a"},
        {"from": "b.drawing", "to": "both.b"}, {"from": "both.drawing", "to": "emit.drawing"}]})";
}

double areaOf(const shape::Contours &contours)
{
    double area = 0;
    for (const shape::Contour &c : contours)
        for (std::size_t i = 0; i < c.size(); ++i) {
            const shape::Point &p = c[i], &q = c[(i + 1) % c.size()];
            area += p.x * q.y - q.x * p.y;
        }
    return std::fabs(area) / 2;
}

double drawnArea(const std::string &line)
{
    const auto at = line.find("\\p1}");
    EXPECT_NE(at, std::string::npos) << line;
    return at == std::string::npos ? 0 : areaOf(shape::readDrawing(line.substr(at + 4)));
}

}

TEST(NodeEffectDrawings, TextToDrawingDrawsEachUnitInItsLinesStyleFont)
{
    BlockGlyphs glyphs;
    NodeEffectOptions options;
    options.glyphs = &glyphs;
    const auto lines = runOn(kTextDrawing, options);
    ASSERT_FALSE(lines.empty());
    EXPECT_NE(lines.front().find("{\\fsp24\\p1}m 0 0 l 10 0 10 48 0 48 m 12 0 l 22 0 22 48 12 48"), std::string::npos)
        << lines.front();
    const auto styles = glyphs.styles();
    ASSERT_FALSE(styles.empty());
    EXPECT_TRUE(std::ranges::all_of(styles, [](const shape::GlyphStyle &g) { return g.family == "Arial"; }));
    EXPECT_TRUE(std::ranges::all_of(styles, [](const shape::GlyphStyle &g) { return g.size == 48; }));
    EXPECT_FALSE(styles.front().bold || styles.front().italic || styles.front().underline || styles.front().strikeOut);
}

TEST(NodeEffectDrawings, TextToDrawingWithoutAFontGivesAnEmptyDrawingAndSaysWhy)
{
    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(kTextDrawing))));
    FakeMeasure measure;
    NodeEffectOptions options;
    options.measure = &measure;
    const auto none = runDocumentGraph(doc, graphLineOf(doc, u8"g"), options);
    ASSERT_TRUE(none.has_value());
    ASSERT_FALSE(none->problems.empty());
    EXPECT_EQ(none->problems.front().node, "glyphs");
    EXPECT_EQ(none->problems.front().message, "has no fonts to draw with, so it gives an empty drawing");

    std::string fixture = readFile(HIKARI_KARAOKE_PRESET_FIXTURES "/fixture.ass");
    fixture.replace(fixture.find("Romaji,Arial"), 12, "Romaji,Missing");
    fixture.insert(fixture.find("Dialogue: "), commentLine("graph g", graphText(graphOf(kTextDrawing))));
    const core::Document missing = load(fixture);
    BlockGlyphs glyphs;
    options.glyphs = &glyphs;
    const auto unread = runDocumentGraph(missing, graphLineOf(missing, u8"g"), options);
    ASSERT_TRUE(unread.has_value());
    ASSERT_FALSE(unread->problems.empty());
    EXPECT_EQ(unread->problems.front().message, "can't read the Style's font \"Missing\", so it gives an empty drawing");
}

TEST(NodeEffectDrawings, CombineUnitesSubtractsIntersectsAndExcludesWithEachScale)
{
    const std::string b = "m 5 5 l 15 5 15 15 5 15";
    const std::map<std::string_view, double> areas{{"unite", 175}, {"subtract", 75}, {"intersect", 25}, {"exclude", 150}};
    for (const auto &[op, area] : areas) {
        const auto lines = runOn(combineGraph(op, b, 1));
        ASSERT_EQ(lines.size(), 3u) << op;
        EXPECT_NEAR(drawnArea(lines.front()), area, 1e-6) << op;
    }
    const auto scaled = runOn(combineGraph("intersect", "m 10 10 l 30 10 30 30 10 30", 2));
    ASSERT_FALSE(scaled.empty());
    EXPECT_NEAR(drawnArea(scaled.front()), 25, 1e-6);
    EXPECT_TRUE(runOn(combineGraph("subtract", "m -5 -5 l 20 -5 20 20 -5 20", 1)).front().ends_with("\\p1}"));
}

TEST(NodeEffectExport, TextToDrawingAndCombineHaveNoTemplateForm)
{
    const std::map<std::string_view, std::string> reasonOf{
        {"text-outlines", "glyphs: draws text with HikariSub's fonts, which the templater can't"},
        {"striped-letters", "striped: combines drawings, which the templater can't"}};
    for (const auto &[example, reason] : reasonOf) {
        const auto lines = exportTemplateLines(graphOf(exampleGraph(example)), u8"g");
        ASSERT_FALSE(lines.has_value()) << example;
        std::set<std::string> reasons;
        for (const NodeEffectProblem &p : lines.error())
            reasons.insert(p.node + ": " + p.message);
        EXPECT_TRUE(reasons.contains(reason)) << example;
    }
}

TEST(NodeEffectExport, HighlightsBecomeMultiAndInlineFxBecomesFx)
{
    const auto flashes = exportTemplateLines(graphOf(exampleGraph("highlight-flashes")), u8"g");
    ASSERT_TRUE(flashes.has_value());
    EXPECT_EQ(*flashes, (std::vector<TemplateLine>{
                            {0, u8"template syl noblank multi",
                             u8"{\\an5\\pos($center,$middle)\\1a&HFF&\\t($start,$end,\\bord5\\3a&HFF&)}"}}));
    const auto paint = exportTemplateLines(graphOf(exampleGraph("paint-and-cloud")), u8"g");
    ASSERT_TRUE(paint.has_value()) << paint.error().front().node << " " << paint.error().front().message;
    std::vector<std::u8string> effects;
    for (const TemplateLine &l : *paint)
        effects.push_back(l.effect);
    EXPECT_EQ(effects, (std::vector<std::u8string>{u8"template syl noblank fx paint", u8"template syl noblank fx cloud",
                                                   u8"code syl", u8"template syl noblank fxgroup g_rest"}));
    EXPECT_EQ(paint->at(2).text, u8"fxgroup[\"g_rest\"] = (syl.inline_fx == \"\")");
}

TEST(NodeEffectExport, HighlightsAndInlineFxATemplateCantFollowBlockTheExport)
{
    const auto blockers = [](std::string_view unit, bool skipBlank, std::string_view between) {
        const auto lines = exportTemplateLines(graphOf(R"({"format": 1, "nodes": [
            {"id": "units", "type": "units.for_each", "fields": {"unit": ")" + std::string(unit) + R"("}},
            {"id": "hl", "type": "units.highlights", "fields": {"skip_blank": )" + (skipBlank ? "true" : "false") + R"(}},
            {"id": "x", "type": ")" + std::string(between) + R"("},
            {"id": "emit", "type": "output.emit"}],
          "wires": [{"from": "units.units", "to": "x.units"}, {"from": "x.units", "to": "hl.units"},
                    {"from": "hl.units", "to": "emit.units"}]})"),
                                               u8"g");
        std::vector<std::string> out;
        if (!lines)
            for (const NodeEffectProblem &p : lines.error())
                out.push_back(p.node);
        return out;
    };
    EXPECT_EQ(blockers("syl", true, "units.inline_fx"), std::vector<std::string>{});
    EXPECT_EQ(blockers("line", true, "units.inline_fx"), std::vector<std::string>{"hl"});
    EXPECT_EQ(blockers("syl", false, "units.inline_fx"), std::vector<std::string>{"hl"});
    EXPECT_EQ(blockers("syl", true, "units.repeat"), std::vector<std::string>{"x"});
    EXPECT_EQ(blockers("syl", true, "units.highlights"), std::vector<std::string>{"x"});
}

TEST(KaraokeSyllables, SplitsAsTheAutomationHelperDoes)
{
    const auto syls = karaokeSyllables("{\\k40}ki{\\kf35}ra {\\k0}", 1000, 4000);
    ASSERT_EQ(syls.size(), 4u);
    EXPECT_EQ(syls[0].text, "");
    EXPECT_EQ(syls[1].text, "ki");
    EXPECT_EQ(syls[2].tag, "kf");
    EXPECT_EQ(syls[2].stripped, "ra ");
    EXPECT_EQ(syls[2].start, 400);
    EXPECT_EQ(syls[2].end, 750);
    const auto plain = karaokeSyllables("no tags", 1000, 4000);
    ASSERT_EQ(plain.size(), 2u);
    EXPECT_EQ(plain[1].start, 0);
    EXPECT_EQ(plain[1].end, 3000);
    EXPECT_EQ(plain[1].duration, 3000);
}

namespace {

std::vector<std::string> blockersOf(std::string_view json)
{
    std::vector<std::string> out;
    const auto lines = exportTemplateLines(graphOf(json), u8"g");
    EXPECT_FALSE(lines.has_value());
    if (!lines)
        for (const NodeEffectProblem &p : lines.error())
            out.push_back(p.node);
    return out;
}

}

TEST(NodeEffectDocument, PlacesInAKaraOKDocumentRoundToTenthsAsKaraOKDoes)
{
    const auto example = std::ranges::find(nodeGraphPresets(), std::string_view("highlight-flashes"),
                                           &NodeGraphPreset::example);
    ASSERT_NE(example, nodeGraphPresets().end());
    core::Document stock = fixtureWith(commentLine("graph g", graphText(graphOf(example->graph))));
    core::Document karaOK = stock;
    ASSERT_TRUE(karaOK.setScriptInfo(u8"Karaoke Templater", u8"karaOK"));
    const auto places = [&](const core::Document &doc) {
        std::vector<std::string> out;
        for (const std::string &line : linesOf(runGraph(doc, u8"g")))
            for (auto at = line.find("\\pos("); at != std::string::npos; at = line.find("\\pos(", at + 1)) {
                const auto from = at + 5, to = line.find(')', from);
                if (to != std::string::npos)
                    out.push_back(line.substr(from, to - from));
            }
        return out;
    };
    const auto whole = places(stock), tenths = places(karaOK);
    ASSERT_FALSE(whole.empty());
    ASSERT_FALSE(tenths.empty());
    EXPECT_TRUE(std::ranges::none_of(whole, [](const std::string &p) { return p.contains('.'); }));
    EXPECT_TRUE(std::ranges::any_of(tenths, [](const std::string &p) { return p.contains('.'); }));
    const auto atMostATenth = [](std::string_view n) {
        if (n.starts_with('-'))
            n.remove_prefix(1);
        const auto dot = n.find('.');
        const auto digits = [](std::string_view d) { return !d.empty() && std::ranges::all_of(d, [](unsigned char c) { return std::isdigit(c) != 0; }); };
        return dot == std::string_view::npos ? digits(n) : digits(n.substr(0, dot)) && n.size() - dot == 2 &&
                                                               digits(n.substr(dot + 1));
    };
    for (const std::string &p : tenths) {
        const auto comma = p.find(',');
        ASSERT_NE(comma, std::string::npos) << p;
        EXPECT_TRUE(atMostATenth(std::string_view(p).substr(0, comma)) &&
                    atMostATenth(std::string_view(p).substr(comma + 1)))
            << p;
    }
}

TEST(NodeEffectExport, ClassicFillBecomesOnePreLineAndLineTemplate)
{
    const auto lines = exportTemplateLines(graphOf(kClassicFill), u8"Classic fill");
    ASSERT_TRUE(lines.has_value());
    const std::vector<TemplateLine> expected{
        {0, u8"template pre-line classic_fill_emit", u8"!retime(\"line\", (-300), 300)!{\\fad(300,300)\\k30}"},
        {0, u8"template line classic_fill_emit", u8"{\\kf$kdur}"}};
    EXPECT_EQ(*lines, expected);
}

TEST(NodeEffectExport, ClassicFillInKaraOKBecomesOneLineAndLsylTemplate)
{
    const auto lines = exportTemplateLines(graphOf(kClassicFill), u8"Classic fill", TemplateFormat::KaraOK);
    ASSERT_TRUE(lines.has_value());
    const std::vector<TemplateLine> expected{
        {0, u8"template line classic_fill_emit", u8"!retime(\"line\", (-300), 300)!{\\fad(300,300)\\k30}"},
        {0, u8"template lsyl classic_fill_emit", u8"{\\kf$kdur}"}};
    EXPECT_EQ(*lines, expected);
}

TEST(NodeEffectExport, KaraOKExportSetsTheModeLineInTheSameStep)
{
    EditSession session(presetDocument(kPresets[1]));
    const std::string before = text(core::encodeAss(session.document()));
    ASSERT_TRUE(exportTemplateLines(session, graphLineOf(session.document(), u8"bounce"), TemplateFormat::KaraOK));
    EXPECT_EQ(session.document().scriptInfo(u8"Karaoke Templater"), u8"karaOK");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(text(core::encodeAss(session.document())), before);
}

TEST(NodeEffectExport, SparklesLoopsAndDrawsWithoutText)
{
    const auto lines = exportTemplateLines(graphOf(kSparkles), u8"s");
    ASSERT_TRUE(lines.has_value());
    ASSERT_EQ(lines->size(), 2u);
    EXPECT_EQ((*lines)[1].layer, 1);
    EXPECT_EQ((*lines)[1].effect, u8"template syl noblank notext loop 8");
    EXPECT_TRUE((*lines)[1].text.ends_with(u8"\\p1}m 0 -5 l 5 0 0 5 -5 0"));
}

TEST(NodeEffectExport, NodesWithoutATemplateFormBlockTheExportByName)
{
    EXPECT_EQ(blockersOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "grad", "type": "colours.gradient"},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "1c"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "grad.colour", "to": "c.colour"}, {"from": "c.tags", "to": "emit.tags"},
                {"from": "syl.units", "to": "emit.units"}]})"),
              std::vector<std::string>{"grad"});
    EXPECT_EQ(blockersOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "info", "type": "units.info"},
        {"id": "long", "type": "math.compare", "fields": {"op": "greater", "b": 300}},
        {"id": "later", "type": "math.calculate", "fields": {"op": "add", "b": 100}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "info.duration", "to": "long.a"}, {"from": "long.result", "to": "emit.when"},
                {"from": "info.start", "to": "later.a"}, {"from": "later.result", "to": "emit.start"},
                {"from": "syl.units", "to": "emit.units"}]})"),
              (std::vector<std::string>{"long", "emit"}));
    EXPECT_EQ(blockersOf(R"({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "time", "type": "time.retime", "fields": {"mode": "syl"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "line.units", "to": "emit.units"}, {"from": "time.start", "to": "emit.start"},
                {"from": "time.end", "to": "emit.end"}]})"),
              std::vector<std::string>{"time"});
}

TEST(NodeEffectExport, AudioPeaksBlockTheExport)
{
    const auto lines = exportTemplateLines(graphOf(peakGraph()), u8"g");
    ASSERT_FALSE(lines.has_value());
    ASSERT_EQ(lines.error().size(), 1u);
    EXPECT_EQ(lines.error().front().node, "peak");
    EXPECT_EQ(lines.error().front().message, "reads the audio, which the templater can't");
}

TEST(NodeEffectExport, StripsCopiesAndDynamicParticlesBlockTheExport)
{
    for (const std::string type : {"units.clip_gradient", "units.array"}) {
        SCOPED_TRACE(type);
        const auto lines = exportTemplateLines(graphOf(R"({"format": 1, "nodes": [
            {"id": "syl", "type": "units.for_each"},
            {"id": "many", "type": ")" + type + R"("},
            {"id": "emit", "type": "output.emit"}],
          "wires": [{"from": "syl.units", "to": "many.units"}, {"from": "many.units", "to": "emit.units"}]})"),
                                               u8"g");
        ASSERT_FALSE(lines.has_value());
        ASSERT_EQ(lines.error().size(), 1u);
        EXPECT_EQ(lines.error().front().node, "many");
        EXPECT_NE(lines.error().front().message.find("which"), std::string::npos);
    }
    const auto dynamicParticles = exportTemplateLines(graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "info", "type": "units.info"},
        {"id": "many", "type": "units.particles"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "many.units"}, {"from": "info.i", "to": "many.count"},
                {"from": "many.units", "to": "emit.units"}]})"),
                                                      u8"g");
    ASSERT_FALSE(dynamicParticles.has_value());
    ASSERT_EQ(dynamicParticles.error().size(), 1u);
    EXPECT_EQ(dynamicParticles.error().front().node, "many");
    EXPECT_NE(dynamicParticles.error().front().message.find("constant whole number"), std::string::npos);
}

TEST(NodeEffectExport, ExportAddsTheTemplateLinesAfterTheGraphInOneStep)
{
    EditSession session(presetDocument(kPresets[1]));
    const std::string before = text(core::encodeAss(session.document()));
    const core::LineId graph = graphLineOf(session.document(), u8"bounce");
    ASSERT_TRUE(exportTemplateLines(session, graph));
    std::vector<const core::LineRecord *> added;
    bool after = false;
    for (const core::LineRecord *l : session.document().lines()) {
        if (after && l->effect.starts_with(u8"template "))
            added.push_back(l);
        after = after || l->id == graph;
    }
    ASSERT_EQ(added.size(), 4u);
    for (const core::LineRecord *l : added) {
        EXPECT_TRUE(l->comment);
        EXPECT_EQ(l->style, u8"Romaji");
        EXPECT_EQ(l->effect, u8"template syl noblank");
    }
    EXPECT_EQ(session.history().back().name, "Export as template lines");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(text(core::encodeAss(session.document())), before);
}

namespace {

constexpr std::string_view kTypewriter = R"({"format": 1, "seed": 0, "target": "lines", "nodes": [
    {"id": "ch", "type": "units.for_each", "fields": {"unit": "char"}},
    {"id": "info", "type": "units.info"},
    {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "ch.units", "to": "emit.units"}, {"from": "info.position", "to": "pos.point"},
    {"from": "pos.tags", "to": "emit.tags"}]})";

constexpr std::string_view kWhole = R"({"format": 1, "seed": 0, "target": "lines", "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
    {"id": "info", "type": "units.info"},
    {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
    {"id": "emit", "type": "output.emit", "fields": {"unit_text": "raw"}}],
  "wires": [
    {"from": "line.units", "to": "emit.units"}, {"from": "info.position", "to": "pos.point"},
    {"from": "pos.tags", "to": "emit.tags"}]})";

core::Document typesettingDocument(std::string_view graphJson)
{
    std::string fixture = readFile(HIKARI_KARAOKE_PRESET_FIXTURES "/fixture.ass");
    fixture.erase(fixture.find("Dialogue: "));
    fixture += commentLine("graph ts", graphText(graphOf(graphJson)));
    fixture += "Dialogue: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,sign,{\\an7\\pos(100,200)\\fs20}ab\n";
    fixture += "Dialogue: 0,0:00:03.00,0:00:04.00,Romaji,,0,0,0,,{\\k40}ki{\\k35}ra\n";
    return load(fixture);
}

core::LineId lineWithText(const core::Document &doc, std::u8string_view needle)
{
    for (const core::LineRecord *l : doc.lines())
        if (l->text.find(needle) != std::u8string::npos && !graphNameOf(*l))
            return l->id;
    ADD_FAILURE() << "no Line with " << narrow(std::u8string(needle));
    return {};
}

NodeEffectOptions onlyLine(core::LineId id)
{
    NodeEffectOptions options;
    options.sources = std::set<core::LineId>{id};
    return options;
}

}

TEST(TypesettingGraphs, RunOnTheChosenLinesOfAnyStyleAtTheirPosition)
{
    const core::Document doc = typesettingDocument(kTypewriter);
    const NodeEffectRun run = runGraph(doc, u8"ts", onlyLine(lineWithText(doc, u8"ab")));
    ASSERT_TRUE(run.typesetting);
    const auto lines = linesOf(run);
    ASSERT_EQ(lines.size(), 2u);
    EXPECT_EQ(lines[0], "Dialogue: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,fx ts,{\\pos(100,200)}a");
    EXPECT_TRUE(lines[1].ends_with("}b"));
    EXPECT_EQ(lines[1].find("{\\pos(100,"), std::string::npos);
    EXPECT_NE(lines[1].find(",200)}b"), std::string::npos);
}

TEST(TypesettingGraphs, KeepTheLinesTagsWithoutItsPosition)
{
    const core::Document doc = typesettingDocument(kWhole);
    const auto lines = linesOf(runGraph(doc, u8"ts", onlyLine(lineWithText(doc, u8"ab"))));
    EXPECT_EQ(lines, (std::vector<std::string>{
                         "Dialogue: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,fx ts,{\\pos(100,200)}{\\an7\\fs20}ab"}));
}

TEST(TypesettingGraphs, NeedChosenLines)
{
    const core::Document doc = typesettingDocument(kWhole);
    FakeMeasure measure;
    NodeEffectOptions options;
    options.measure = &measure;
    const auto run = runDocumentGraph(doc, graphLineOf(doc, u8"ts"), options);
    ASSERT_TRUE(run);
    EXPECT_FALSE(run->ran);
    ASSERT_EQ(run->problems.size(), 1u);
    EXPECT_EQ(run->problems[0].message, "targets the Lines you choose, and none were chosen");
}

TEST(TypesettingGraphs, ApplyPutsTheLinesAfterTheirSourceAndARunAgainChangesNothing)
{
    core::Document doc = typesettingDocument(kTypewriter);
    const core::LineId sign = lineWithText(doc, u8"ab");
    const std::string untouched = "Dialogue: 0,0:00:03.00,0:00:04.00,Romaji,,0,0,0,,{\\k40}ki{\\k35}ra";
    ASSERT_TRUE(applyNodeEffect(doc, runGraph(doc, u8"ts", onlyLine(sign))));
    std::vector<std::string> order;
    for (const core::LineRecord *l : doc.lines())
        if (!graphNameOf(*l))
            order.push_back(narrow(core::legacy::assLineText(*l)));
    ASSERT_EQ(order.size(), 4u);
    EXPECT_EQ(order[0], "Comment: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,sign,{\\an7\\pos(100,200)\\fs20}ab");
    EXPECT_TRUE(order[1].ends_with("}a"));
    EXPECT_TRUE(order[2].ends_with("}b"));
    EXPECT_EQ(order[3], untouched);

    const std::string once = text(core::encodeAss(doc));
    ASSERT_TRUE(applyNodeEffect(doc, runGraph(doc, u8"ts", onlyLine(sign))));
    EXPECT_EQ(text(core::encodeAss(doc)), once);

    core::Document reread = load(once);
    ASSERT_TRUE(applyNodeEffect(reread, runGraph(reread, u8"ts", onlyLine(lineWithText(reread, u8"ab")))));
    EXPECT_EQ(text(core::encodeAss(reread)), once);
}

TEST(TypesettingGraphs, TargetIsKaraokeOrLines)
{
    const NodeGraph graph = graphOf(kWhole);
    EXPECT_EQ(graph.target, GraphTarget::Lines);
    EXPECT_EQ(graphJson(graph), graphJson(graphOf(graphText(graph))));
    EXPECT_EQ(graphJson(graph).find("format")->asInt(), kNodeGraphFormat);
    EXPECT_EQ(graphJson(graph).find("target")->asString(), "lines");
    EXPECT_EQ(graphJson(graphOf(kBounce)).find("target"), nullptr);
    EXPECT_FALSE(parseGraph(R"({"format": 1, "target": "words", "nodes": []})"));
}

TEST(TypesettingGraphs, LinePlacementReadsTheFirstAnAndPosition)
{
    const LinePlacement p = linePlacement(R"({\fs20\move(10.5,20,30,40)\an9}a{\pos(1,2)\an1\b1}b)", 2);
    EXPECT_EQ(p.align, 9);
    ASSERT_TRUE(p.pos);
    EXPECT_EQ(*p.pos, (std::pair{10.5, 20.0}));
    EXPECT_EQ(p.rawWithoutPosition, R"({\fs20\an9}a{\an1\b1}b)");
    const LinePlacement none = linePlacement("{\\pos(1)}x{}", 8);
    EXPECT_EQ(none.align, 8);
    EXPECT_FALSE(none.pos);
    EXPECT_EQ(none.rawWithoutPosition, "x{}");
}

namespace {

core::Document libraryDocument(const TypesettingGraph &g)
{
    std::string fixture = readFile(HIKARI_KARAOKE_PRESET_FIXTURES "/fixture.ass");
    fixture.erase(fixture.find("Dialogue: "));
    fixture += commentLine("graph lib", graphText(graphOf(g.graph)));
    fixture += "Dialogue: 2,0:00:01.00,0:00:01.25,Other,,0,0,0,sign,{\\an8\\pos(640,100)\\bord3}Hi กิน\n";
    fixture += "Dialogue: 0,0:00:03.00,0:00:04.00,Romaji,,0,0,0,,{\\k40}ki{\\k35}ra\n";
    return load(fixture);
}

}

TEST(TypesettingGraphs, LibraryGraphsGiveTheirGoldens)
{
    ASSERT_FALSE(typesettingGraphs().empty());
    for (const TypesettingGraph &g : typesettingGraphs()) {
        SCOPED_TRACE(std::string(g.id));
        EXPECT_TRUE(validateGraph(graphOf(g.graph)).empty());
        const core::Document doc = libraryDocument(g);
        const core::LineId sign = lineWithText(doc, u8"Hi");
        NodeEffectOptions oneThread = onlyLine(sign);
        oneThread.threads = 1;
        const auto lines = linesOf(runGraph(doc, u8"lib", onlyLine(sign)));
        ASSERT_FALSE(lines.empty());
        EXPECT_EQ(lines, linesOf(runGraph(doc, u8"lib", oneThread)));
        std::string got;
        for (const std::string &line : lines)
            got += line + "\n";
        const std::string golden = std::string(HIKARI_TYPESETTING_GOLDENS "/") + std::string(g.id) + ".txt";
        if (std::getenv("HIKARI_WRITE_GOLDENS"))
            std::ofstream(golden, std::ios::binary) << got;
        EXPECT_EQ(got, readFile(golden));
    }
}

TEST(TypesettingGraphs, KaraokeToAlphaKeepsTheSyllableTiming)
{
    const auto all = typesettingGraphs();
    const auto it = std::ranges::find_if(all, [](const TypesettingGraph &g) { return g.id == "karaoke-to-alpha"; });
    ASSERT_NE(it, all.end());
    const core::Document doc = libraryDocument(*it);
    std::vector<std::string> times;
    for (const std::string &line : linesOf(runGraph(doc, u8"lib", onlyLine(lineWithText(doc, u8"ki")))))
        times.push_back(line.substr(12, 21) + line.substr(line.rfind('}') + 1));
    EXPECT_EQ(times, (std::vector<std::string>{"0:00:03.00,0:00:04.00ki", "0:00:03.40,0:00:04.00ra"}));
}

TEST(NodeEffects, AFileWithPlayResKeepsIt)
{
    core::Document doc = typesettingDocument(kTypewriter);
    const NodeEffectRun run = runGraph(doc, u8"ts", onlyLine(lineWithText(doc, u8"ab")));
    EXPECT_FALSE(run.resolution);
    ASSERT_TRUE(applyNodeEffect(doc, run));
    EXPECT_EQ(writtenScriptResolution(doc), (Resolution{1280, 720}));
}

namespace {

template <typename Graph>
auto &nodeNamed(Graph &graph, std::string_view id)
{
    const auto it = std::ranges::find(graph.nodes, id, &GraphNode::id);
    EXPECT_NE(it, graph.nodes.end()) << id;
    return *it;
}

NodeGraph withBypassed(std::string_view json, std::string_view id)
{
    NodeGraph graph = graphOf(json);
    nodeNamed(graph, id).bypass = true;
    return graph;
}

NodeGraph withoutNode(std::string_view json, std::string_view id, std::vector<GraphWire> wires)
{
    NodeGraph graph = graphOf(json);
    std::erase_if(graph.nodes, [&](const GraphNode &n) { return n.id == id; });
    std::erase_if(graph.wires, [&](const GraphWire &w) { return w.from.node == id || w.to.node == id; });
    graph.wires.insert(graph.wires.end(), wires.begin(), wires.end());
    return graph;
}

std::vector<std::string> fillLines(const NodeGraph &graph)
{
    return linesOf(runGraph(fixtureWith(commentLine("graph fill", graphText(graph)) + commentLine("", "")), u8"fill"));
}

bool hasWire(const NodeGraph &graph, std::string_view from, std::string_view to)
{
    return std::ranges::any_of(graph.wires, [&](const GraphWire &w) {
        return w.from.node + "." + w.from.port == from && w.to.node + "." + w.to.port == to;
    });
}

}

TEST(NodeGraphFormat, BypassCollapsedShownViaAndFramesRoundTripAndAreWrittenOnlyWhenUsed)
{
    const std::string plain = graphText(graphOf(kClassicFill));
    for (const char *key : {"bypass", "collapsed", "shown", "via", "frames"})
        EXPECT_EQ(plain.find(key), std::string::npos) << key;

    NodeGraph graph = graphOf(kClassicFill);
    nodeNamed(graph, "k").bypass = true;
    nodeNamed(graph, "fade").collapsed = true;
    nodeNamed(graph, "fade").shown = {"fade_in", "fade_out"};
    graph.wires[0].via = {{10, 20}, {30.5, -4}};
    graph.frames = {{"Intro", {0, 0}, {400, 220}}};
    const std::string text = graphText(graph);
    const auto back = parseGraph(text);
    ASSERT_TRUE(back) << back.error().message;
    EXPECT_EQ(graphText(*back), text);
    EXPECT_TRUE(nodeNamed(*back, "k").bypass);
    EXPECT_EQ(back->wires[0].via, graph.wires[0].via);
    ASSERT_EQ(back->frames.size(), 1u);
    EXPECT_EQ(back->frames[0].title, "Intro");
    EXPECT_EQ(back->frames[0].size, (std::pair{400.0, 220.0}));

    EXPECT_TRUE(parseGraph(R"({"format": 1, "nodes": [{"id": "g", "type": "groups.group", "fields": {"graph": {
        "nodes": [], "frames": [{"title": "Inside", "at": [0, 0], "size": [100, 60]}]}}}]})"));
    const auto refused = [](std::string_view json) {
        const auto graph = parseGraph(json);
        return graph ? std::string("read") : graph.error().message;
    };
    EXPECT_EQ(refused(R"({"format": 1, "nodes": [{"id": "a", "type": "values.number", "bypass": "yes"}]})"),
              "bypass is not true or false");
    EXPECT_EQ(refused(R"({"format": 1, "nodes": [{"id": "a", "type": "values.number", "shown": [1]}]})"),
              "shown is not a list of input names");
    EXPECT_EQ(refused(R"({"format": 1, "nodes": [{"id": "a", "type": "values.number", "shown": ["value", "value"]}]})"),
              "shown names \"value\" twice");
    EXPECT_EQ(refused(R"({"format": 1, "nodes": [], "wires": [{"from": "a.b", "to": "c.d", "via": [[1]]}]})"),
              "wires[0] has via that is not a list of [x, y]");
    EXPECT_EQ(refused(R"({"format": 1, "nodes": [], "frames": [{"title": "a", "at": [0, 0], "size": [0, 5]}]})"),
              "frames[0] needs a title, \"at\" as [x, y] and \"size\" as [w, h] above 0");
}

TEST(NodeEffectsBypass, ABypassedNodePassesOnItsFirstInputOfTheSameType)
{
    const NodeGraph bypassed = withBypassed(kClassicFill, "k");
    EXPECT_TRUE(validateGraph(bypassed).empty());
    const std::vector<std::string> lines = fillLines(bypassed);
    ASSERT_FALSE(lines.empty());
    EXPECT_EQ(lines, fillLines(withoutNode(kClassicFill, "k", {{{"fade", "tags"}, {"emit", "tags"}, {}}})));
    EXPECT_NE(lines.front().find("\\fad(300,300)"), std::string::npos) << lines.front();
    EXPECT_EQ(lines.front().find("\\k30"), std::string::npos) << lines.front();
    EXPECT_EQ(bypassPasses(nodeNamed(bypassed, "k")).front().input, "before");
}

TEST(NodeEffectsBypass, AnOutputWithNothingToPassLeavesTheNodesItFeedsOnTheirFields)
{
    const NodeGraph bypassed = withBypassed(kClassicFill, "fade");
    EXPECT_TRUE(validateGraph(bypassed).empty());
    const std::vector<std::string> lines = fillLines(bypassed);
    ASSERT_FALSE(lines.empty());
    EXPECT_EQ(lines, fillLines(withoutNode(kClassicFill, "fade", {})));
    EXPECT_EQ(lines.front().find("\\fad"), std::string::npos) << lines.front();
}

TEST(NodeEffectsBypass, InsideAGroupOrOnAGroupItPassesThroughTheGroupsWires)
{
    const std::string_view grouped = R"({"format": 1, "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
    {"id": "in", "type": "values.number", "fields": {"value": 300}},
    {"id": "intro", "type": "groups.group", "fields": {"graph": {"nodes": [
        {"id": "input", "type": "groups.input", "fields": {"ports": [{"name": "fade_in", "type": "Time"}]}},
        {"id": "fade", "type": "tags.fade"},
        {"id": "k", "type": "tags.tag", "fields": {"tag": "k", "value": 30}},
        {"id": "output", "type": "groups.output", "fields": {"ports": [{"name": "tags", "type": "Tags"}]}}],
      "wires": [{"from": "input.fade_in", "to": "fade.fade_in"}, {"from": "fade.tags", "to": "k.before"},
                {"from": "k.tags", "to": "output.tags"}]}}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [{"from": "in.value", "to": "intro.fade_in"}, {"from": "line.units", "to": "emit.units"},
            {"from": "intro.tags", "to": "emit.tags"}]})";
    NodeGraph inner = graphOf(grouped);
    GraphNode &intro = nodeNamed(inner, "intro");
    Json innerGraph = intro.fields["graph"];
    Json nodes = Json::array();
    for (Json node : innerGraph.find("nodes")->asArray()) {
        if (node.find("id")->asString() == "k")
            node["bypass"] = Json(true);
        nodes.push(std::move(node));
    }
    innerGraph["nodes"] = std::move(nodes);
    intro.fields["graph"] = std::move(innerGraph);
    const auto flatInner = flattenGraph(inner);
    ASSERT_TRUE(flatInner);
    EXPECT_TRUE(hasWire(*flatInner, "intro/fade.tags", "emit.tags"));
    EXPECT_FALSE(std::ranges::any_of(flatInner->nodes, [](const GraphNode &n) { return n.id == "intro/k"; }));
    ASSERT_EQ(bypassedNodes(inner).size(), 1u);
    EXPECT_EQ(bypassedNodes(inner).front().id, "intro/k");

    const NodeGraph group = withBypassed(grouped, "intro");
    const auto flatGroup = flattenGraph(group);
    ASSERT_TRUE(flatGroup);
    EXPECT_FALSE(std::ranges::any_of(flatGroup->nodes, [](const GraphNode &n) { return n.id.starts_with("intro"); }));
    EXPECT_FALSE(std::ranges::any_of(flatGroup->wires, [](const GraphWire &w) { return w.to.node == "emit" && w.to.port == "tags"; }));
    EXPECT_TRUE(validateGraph(group).empty());
}

TEST(NodeEffectsBypass, ABypassedNodeIsNotCheckedButWhatItCutsOffIs)
{
    NodeGraph broken = withBypassed(kClassicFill, "k");
    nodeNamed(broken, "k").fields["value"] = Json("thirty");
    EXPECT_TRUE(validateGraph(broken).empty());
    EXPECT_EQ(validateGraph(withBypassed(kClassicFill, "line")),
              (std::vector<GraphProblem>{{"emit", "units", "needs units wired in"}}));
    NodeGraph loop = graphOf(R"({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each"}, {"id": "a", "type": "tags.fade", "bypass": true},
        {"id": "b", "type": "tags.fade", "bypass": true}, {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "line.units", "to": "emit.units"}, {"from": "a.tags", "to": "b.before"},
                {"from": "b.tags", "to": "a.before"}, {"from": "b.tags", "to": "emit.tags"}]})");
    ASSERT_FALSE(flattenGraph(loop));
    EXPECT_EQ(flattenGraph(loop).error().message, "is bypassed in a loop");
}

TEST(NodeEffectExport, ABypassedNodeExportsAsItsPassThrough)
{
    const auto lines = exportTemplateLines(withBypassed(kClassicFill, "k"), u8"Classic fill");
    ASSERT_TRUE(lines.has_value());
    const std::vector<TemplateLine> expected{
        {0, u8"template pre-line classic_fill_emit", u8"!retime(\"line\", (-300), 300)!{\\fad(300,300)}"},
        {0, u8"template line classic_fill_emit", u8"{\\kf$kdur}"}};
    EXPECT_EQ(*lines, expected);
}

TEST(NodeEffects, EveryNewTagEvaluatesAndExports)
{
    const std::string json = R"({"format": 1, "nodes": [
        {"id": "fe_u", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "t_kt", "type": "tags.tag", "fields": {"tag": "kt", "value": 25}},
        {"id": "t_fe", "type": "tags.tag", "fields": {"tag": "fe", "value": 128}},
        {"id": "t_pbo", "type": "tags.tag", "fields": {"tag": "pbo", "value": -12}},
        {"id": "t_a", "type": "tags.tag", "fields": {"tag": "a", "value": 6}},
        {"id": "t_fr", "type": "tags.tag", "fields": {"tag": "fr", "value": 45}},
        {"id": "t_c", "type": "tags.tag", "fields": {"tag": "c", "colour": "#112233"}},
        {"id": "t_fade", "type": "tags.tag", "fields": {"tag": "fade", "fade": [255, 0, 200, 0, 100, 400, 500]}},
        {"id": "t_clip", "type": "tags.tag", "fields": {"tag": "clip", "drawing": "m 0 0 l 10 0 10 10"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "fe_u.units", "to": "emit.units"},
        {"from": "t_kt.tags", "to": "t_fe.before"},
        {"from": "t_fe.tags", "to": "t_pbo.before"},
        {"from": "t_pbo.tags", "to": "t_a.before"},
        {"from": "t_a.tags", "to": "t_fr.before"},
        {"from": "t_fr.tags", "to": "t_c.before"},
        {"from": "t_c.tags", "to": "t_fade.before"},
        {"from": "t_fade.tags", "to": "t_clip.before"},
        {"from": "t_clip.tags", "to": "emit.tags"}]})";
    const NodeGraph g = graphOf(json);
    EXPECT_TRUE(validateGraph(g).empty());
    const core::Document doc = fixtureWith(commentLine("graph tags", graphText(g)));
    const NodeEffectRun run = runGraph(doc, u8"tags");
    ASSERT_FALSE(run.lines.empty());
    const std::string text = narrow(run.lines.front().text);
    const std::string want =
        "{\\kt25\\fe128\\pbo-12\\a6\\fr45\\c&H332211&\\fade(255,0,200,0,100,400,500)\\clip(m 0 0 l 10 0 10 10)}";
    EXPECT_TRUE(text.starts_with(want)) << text;

    const auto exported = exportTemplateLines(g, u8"tags");
    ASSERT_TRUE(exported.has_value());
    ASSERT_EQ(exported->size(), 1u);
    EXPECT_EQ(narrow(exported->front().text), want);
}

TEST(NodeEffects, SeveralTagsEvaluatesConstantsWiredInputsAndExports)
{
    const std::string json = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "num", "type": "values.number", "fields": {"value": 30}},
        {"id": "col", "type": "values.colour", "fields": {"value": "#40A0FF"}},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "an", "value": 5},
            {"tag": "pos", "value": [0, 0], "input": true},
            {"tag": "frz", "value": 0, "input": true},
            {"tag": "c", "value": "#FFFFFF", "input": true},
            {"tag": "blur", "value": 2},
            {"tag": "fn", "value": "Arial"},
            {"tag": "r", "value": "Default"},
            {"tag": "clip", "value": [1, 2, 3, 4]},
            {"tag": "fade", "value": [255, 0, 255, 0, 200, 800, 1000]}
        ]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "info.position", "to": "many.pos"},
        {"from": "num.value", "to": "many.frz"},
        {"from": "col.value", "to": "many.c"},
        {"from": "many.tags", "to": "emit.tags"}]})";
    const NodeGraph g = graphOf(json);
    EXPECT_TRUE(validateGraph(g).empty());
    const auto ports = nodePorts(nodeNamed(g, "many"));
    ASSERT_TRUE(ports.has_value());
    ASSERT_EQ(ports->inputs.size(), 4u);
    EXPECT_EQ(ports->inputs[1].name, "pos");
    EXPECT_EQ(ports->inputs[1].type, PortType::Point);
    EXPECT_EQ(ports->inputs[2].name, "frz");
    EXPECT_EQ(ports->inputs[2].type, PortType::Number);
    EXPECT_EQ(ports->inputs[3].name, "c");
    EXPECT_EQ(ports->inputs[3].type, PortType::Colour);

    const core::Document doc = fixtureWith(commentLine("graph many", graphText(g)));
    const NodeEffectRun run = runGraph(doc, u8"many");
    ASSERT_FALSE(run.lines.empty());
    const std::string text = narrow(run.lines.front().text);
    EXPECT_NE(text.find("\\an5\\pos("), std::string::npos) << text;
    EXPECT_NE(text.find("\\frz30\\c&HFFA040&\\blur2\\fnArial\\rDefault\\clip(1,2,3,4)\\fade(255,0,255,0,200,800,1000)}"),
              std::string::npos) << text;

    const auto exported = exportTemplateLines(g, u8"many");
    ASSERT_TRUE(exported.has_value());
    ASSERT_EQ(exported->size(), 1u);
    EXPECT_EQ(narrow(exported->front().text),
              "{\\an5\\pos($x,$y)\\frz30\\c&HFFA040&\\blur2\\fnArial\\rDefault\\clip(1,2,3,4)\\fade(255,0,255,0,200,800,1000)}");
}

TEST(NodeEffects, SeveralTagsValidationCatchesBadRowsAndDuplicateInputPorts)
{
    const NodeGraph dup = graphOf(R"({"format": 1, "nodes": [
        {"id": "u", "type": "units.for_each"},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "frz", "value": 10, "input": true},
            {"tag": "frz", "value": 20, "input": true}
        ]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "u.units", "to": "emit.units"}, {"from": "many.tags", "to": "emit.tags"}]})");
    EXPECT_FALSE(validateGraph(dup).empty());

    const NodeGraph badFade = graphOf(R"({"format": 1, "nodes": [
        {"id": "u", "type": "units.for_each"},
        {"id": "t", "type": "tags.tag", "fields": {"tag": "fade", "fade": [300, 0, 255, 0, 100, 200, 300]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "u.units", "to": "emit.units"}, {"from": "t.tags", "to": "emit.tags"}]})");
    EXPECT_FALSE(validateGraph(badFade).empty());
}

namespace {

std::string calculateGraph(std::string_view fields, std::string_view wires = {})
{
    return R"({"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "info", "type": "units.info"},
    {"id": "calc", "type": "math.calculate", "fields": )" +
           std::string(fields) + R"(},
    {"id": "size", "type": "tags.tag", "fields": {"tag": "fs"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [{"from": "calc.result", "to": "size.value"}, {"from": "size.tags", "to": "emit.tags"},
            {"from": "syl.units", "to": "emit.units"})" +
           std::string(wires) + "]}";
}

double sizeOf(const std::string &line)
{
    const auto at = line.find("\\fs");
    return at == std::string::npos ? std::nan("") : std::stod(line.substr(at + 3));
}

}

TEST(NodeMath, TheNewOperationsGiveTheirValues)
{
    using node_math::calculated;
    const auto value = [](std::string_view op, node_math::Operands in) { return calculated(op, in).value; };
    EXPECT_EQ(value("clamp", {.a = 15, .b = 0, .c = 10}), 10);
    EXPECT_EQ(value("lerp", {.a = 10, .b = 20, .c = 0.25}), 12.5);
    EXPECT_EQ(value("map_range", {.a = 5, .b = 0, .c = 10, .d = 100, .e = 200}), 150);
    EXPECT_EQ(value("snap", {.a = 7.3, .b = 0.5}), 7.5);
    EXPECT_EQ(value("snap", {.a = 7.3, .b = 0}), 7.3);
    EXPECT_EQ(value("sign", {.a = -3}), -1);
    EXPECT_EQ(value("fraction", {.a = -1.25}), 0.75);
    EXPECT_EQ(value("exp", {.a = 1}), 2.718282);
    EXPECT_EQ(value("log", {.a = 10}), 2.302585);
    EXPECT_EQ(value("tangent", {.a = 45}), 1);
    EXPECT_EQ(value("atan2", {.a = 1, .b = -1}), 135);
    EXPECT_EQ(value("distance", {.p = {1, 1}, .q = {4, 5}}), 5);
    EXPECT_EQ(value("angle", {.p = {0, 0}, .q = {10, -10}}), 45);
    EXPECT_EQ(value("wave_sine", {.a = 0.5, .b = 0, .c = 10}), 10);
    EXPECT_EQ(value("wave_sine", {.a = 1.25, .b = 0, .c = 10}), 5);
    EXPECT_EQ(value("wave_triangle", {.a = 0.75, .b = 0, .c = 10}), 5);
    EXPECT_EQ(value("wave_square", {.a = 1.6, .b = 0, .c = 10}), 10);
    EXPECT_EQ(value("wave_saw", {.a = -0.25, .b = 0, .c = 8}), 6);
    EXPECT_EQ(value("ease", {.a = 0.5, .ease = "in"}), 0.25);
    EXPECT_EQ(calculated("square_root", {.a = -4}).problem, "takes the square root of a negative number, so it gives 0");
    EXPECT_EQ(calculated("log", {.a = 0}).problem, "takes the log of 0 or less, so it gives 0");
    EXPECT_FALSE(calculated("square_root", {.a = 9}).problem);
}

TEST(NodeEffects, CalculateReadsOnlyTheInputsItsOperationUses)
{
    const auto lines = runOn(calculateGraph(R"({"op": "map_range", "b": 0, "c": 10, "d": 100, "e": 200})",
                                            R"(, {"from": "info.i", "to": "calc.a"})"));
    ASSERT_FALSE(lines.empty());
    for (const std::string &line : lines) {
        const double index = (sizeOf(line) - 100) / 10;
        EXPECT_TRUE(index >= 1 && index == std::floor(index)) << line;
    }
    EXPECT_TRUE(std::ranges::any_of(lines, [](const std::string &l) { return sizeOf(l) == 110; }));
    EXPECT_TRUE(std::ranges::any_of(lines, [](const std::string &l) { return sizeOf(l) == 120; }));
    const auto added = runOn(calculateGraph(R"({"op": "add", "a": 2, "b": 3})", R"(, {"from": "info.i", "to": "calc.c"})"));
    ASSERT_FALSE(added.empty());
    EXPECT_TRUE(std::ranges::all_of(added, [](const std::string &l) { return sizeOf(l) == 5; }));
}

TEST(NodeEffects, ASquareRootOfANegativeNumberGivesZeroAndAProblemAtTheNode)
{
    static FakeMeasure measure;
    NodeEffectOptions options;
    options.measure = &measure;
    const core::Document doc =
        fixtureWith(commentLine("graph g", graphText(graphOf(calculateGraph(R"({"op": "square_root", "a": -4})")))));
    const auto run = runDocumentGraph(doc, graphLineOf(doc, u8"g"), options);
    ASSERT_TRUE(run);
    ASSERT_FALSE(run->lines.empty());
    EXPECT_EQ(sizeOf(linesOf(*run).front()), 0);
    ASSERT_FALSE(run->problems.empty());
    EXPECT_EQ(run->problems.front().node, "calc");
    EXPECT_EQ(run->problems.front().message, "takes the square root of a negative number, so it gives 0");
}

TEST(NodeEffectExport, TheMathSetExportsAsLuaAndFoldsConstants)
{
    const auto mapped = exportTemplateLines(
        graphOf(calculateGraph(R"({"op": "map_range", "b": 0, "c": 10, "d": 100, "e": 200})",
                               R"(, {"from": "info.i", "to": "calc.a"})")),
        u8"g");
    ASSERT_TRUE(mapped.has_value());
    const std::u8string text = mapped->back().text;
    EXPECT_TRUE(text.contains(u8"(function(v, fl, fh, tl, th) return tl + (v - fl) * (th - tl) / (fh - fl) end)("))
        << narrow(text);
    const auto folded = exportTemplateLines(graphOf(calculateGraph(R"({"op": "wave_triangle", "a": 0.75, "c": 10})")), u8"g");
    ASSERT_TRUE(folded.has_value());
    EXPECT_TRUE(folded->back().text.contains(u8"\\fs5")) << narrow(folded->back().text);
}

TEST(NodeEffects, RandomGraphScopeMatchesAcrossLinesAndChangesWithSeed)
{
    using namespace node_random;
    EXPECT_EQ(scope("graph"), Scope::Graph);
    EXPECT_EQ(scope("line"), Scope::Line);
    EXPECT_EQ(scope("unit"), Scope::Unit);
    EXPECT_EQ(scope("element"), Scope::Element);
    EXPECT_EQ(scope("other"), std::nullopt);
    const std::pair<int, int> loopA{1, 1}, loopB{1, 2};
    const Place a{1000, "line one", 1, 0, -1, -1, {&loopA, 1}};
    const Place b{5000, "line two", 1, 3, -1, -1, {&loopB, 1}};
    EXPECT_EQ(seed(Scope::Graph, a, 7, 2, "r"), seed(Scope::Graph, b, 7, 2, "r"));
    EXPECT_NE(seed(Scope::Graph, a, 7, 2, "r"), seed(Scope::Graph, a, 8, 2, "r"));
    EXPECT_NE(seed(Scope::Graph, a, 7, 2, "r"), seed(Scope::Graph, a, 7, 3, "r"));
    EXPECT_NE(seed(Scope::Graph, a, 7, 2, "r"), seed(Scope::Graph, a, 7, 2, "r2"));
    EXPECT_NE(seed(Scope::Line, a, 7, 2, "r"), seed(Scope::Line, b, 7, 2, "r"));
    const Place a2{1000, "line one", 1, 1, -1, -1, {&loopA, 1}};
    EXPECT_EQ(seed(Scope::Line, a, 7, 2, "r"), seed(Scope::Line, a2, 7, 2, "r"));
    EXPECT_NE(seed(Scope::Unit, a, 7, 2, "r"), seed(Scope::Unit, a2, 7, 2, "r"));
    const Place aLoop2{1000, "line one", 1, 0, -1, -1, {&loopB, 1}};
    EXPECT_EQ(seed(Scope::Unit, a, 7, 2, "r"), seed(Scope::Unit, aLoop2, 7, 2, "r"));
    EXPECT_NE(seed(Scope::Element, a, 7, 2, "r"), seed(Scope::Element, aLoop2, 7, 2, "r"));

    const auto graphWith = [](std::int64_t graphSeed, std::string_view scopeName) {
        return R"({"format": 1, "seed": )" + std::to_string(graphSeed) + R"(, "nodes": [
            {"id": "syl", "type": "units.for_each"},
            {"id": "r", "type": "math.random", "fields": {"min": 10, "max": 90, "scope": ")" +
               std::string(scopeName) + R"("}},
            {"id": "fs", "type": "tags.tag", "fields": {"tag": "fs"}},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "syl.units", "to": "emit.units"}, {"from": "r.value", "to": "fs.value"},
            {"from": "fs.tags", "to": "emit.tags"}]})";
    };
    const auto graphLines = runOn(graphWith(7, "graph"));
    ASSERT_GT(graphLines.size(), 10u);
    std::set<double> sizes;
    for (const std::string &l : graphLines)
        sizes.insert(sizeOf(l));
    EXPECT_EQ(sizes.size(), 1u);
    const auto differentSeed = runOn(graphWith(8, "graph"));
    EXPECT_NE(sizeOf(differentSeed.front()), *sizes.begin());
    const auto exported = exportTemplateLines(graphOf(graphWith(7, "graph")), u8"g");
    ASSERT_TRUE(exported.has_value());
    ASSERT_EQ(exported->size(), 2u);
    EXPECT_EQ(exported->front().effect, u8"code once");
}

TEST(NodeEffectsParticles, ScopeControlsWhetherLinesUnitsAndRepeatsShareParticles)
{
    const auto graphWith = [](std::string_view scopeName) {
        return R"({"format": 1, "seed": 5, "nodes": [
            {"id": "syl", "type": "units.for_each"},
            {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
            {"id": "spark", "type": "units.particles", "fields": {"count": 3, "width": 40, "height": 20, "scope": ")" +
               std::string(scopeName) + R"("}},
            {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "syl.units", "to": "rep.units"}, {"from": "rep.units", "to": "spark.units"},
            {"from": "spark.offset", "to": "pos.point"}, {"from": "spark.units", "to": "emit.units"},
            {"from": "pos.tags", "to": "emit.tags"}]})";
    };
    const auto offsetsOf = [](const std::vector<std::string> &lines) {
        std::set<std::string> unique;
        for (const std::string &l : lines)
            unique.insert(between(l, "\\pos(", ')'));
        return unique;
    };
    const auto graphRun = runOn(graphWith("graph"));
    const auto lineRun = runOn(graphWith("line"));
    const auto unitRun = runOn(graphWith("unit"));
    const auto elementRun = runOn(graphWith("element"));
    ASSERT_EQ(graphRun.size(), 17u * 2u * 3u);
    EXPECT_EQ(offsetsOf(graphRun).size(), 3u);
    EXPECT_EQ(offsetsOf(lineRun).size(), 3u * 3u);
    EXPECT_EQ(offsetsOf(unitRun).size(), 17u * 3u);
    EXPECT_EQ(offsetsOf(elementRun).size(), 17u * 2u * 3u);
    EXPECT_FALSE(exportTemplateLines(graphOf(graphWith("element")), u8"g").has_value());
}

TEST(NodeEffects, PiecesOfOneUnitShareTheirFrames)
{
    static FakeMeasure measure;
    NodeEffectOptions options;
    options.measure = &measure;
    const std::string graph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "frames", "type": "units.frames", "fields": {"step": 33.333}},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "t", "type": "time.retime", "fields": {"mode": "sylpct", "start_offset": 0, "end_offset": 50}},
        {"id": "e1", "type": "output.emit", "fields": {"layer": 0}},
        {"id": "e2", "type": "output.emit", "fields": {"layer": 1}}],
      "wires": [
        {"from": "syl.units", "to": "frames.units"}, {"from": "frames.units", "to": "rep.units"},
        {"from": "rep.units", "to": "e1.units"}, {"from": "frames.start", "to": "e1.start"},
        {"from": "frames.end", "to": "e1.end"},
        {"from": "syl.units", "to": "e2.units"}, {"from": "t.start", "to": "e2.start"},
        {"from": "t.end", "to": "e2.end"}]})";
    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(graph))));
    const auto run = runDocumentGraph(doc, graphLineOf(doc, u8"g"), options);
    ASSERT_TRUE(run);
    ASSERT_FALSE(run->lines.empty());
    std::vector<const core::LineRecord *> frameLines;
    for (const core::LineRecord &l : run->lines) {
        EXPECT_EQ(l.start.value.microseconds() % 10000, 0);
        EXPECT_EQ(l.end.value.microseconds() % 10000, 0);
        EXPECT_EQ(l.start.lexeme, core::legacy::assTimeText(l.start.value.microseconds() / 1000));
        EXPECT_EQ(l.end.lexeme, core::legacy::assTimeText(l.end.value.microseconds() / 1000));
        if (l.layer.value == 0)
            frameLines.push_back(&l);
    }
    ASSERT_GE(frameLines.size(), 4u);
    for (std::size_t i = 0; i + 1 < frameLines.size(); i += 2) {
        EXPECT_EQ(frameLines[i]->start.value, frameLines[i + 1]->start.value);
        EXPECT_EQ(frameLines[i]->end.value, frameLines[i + 1]->end.value);
    }
    EXPECT_EQ(frameLines[0]->end.value, frameLines[2]->start.value);
}

TEST(NodeEffects, RectangleClipDrawingsWriteAsRectanglesInEngineAndExport)
{
    const auto clipGraph = [](std::string_view tag, std::string_view shape, int scale = 1) {
        return R"({"format": 1, "nodes": [
            {"id": "syl", "type": "units.for_each"},
            {"id": "s", "type": "drawings.shape", "fields": {"shape": ")" +
               std::string(shape) + R"(", "scale": )" + std::to_string(scale) + R"(}},
            {"id": "c", "type": "tags.tag", "fields": {"tag": ")" +
               std::string(tag) + R"("}},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "syl.units", "to": "emit.units"}, {"from": "s.drawing", "to": "c.drawing"},
            {"from": "c.tags", "to": "emit.tags"}]})";
    };
    const auto checkBoth = [&](std::string_view tag, std::string_view shape, int scale, std::string_view expected) {
        const std::string g = clipGraph(tag, shape, scale);
        const auto lines = runOn(g);
        ASSERT_FALSE(lines.empty());
        EXPECT_TRUE(lines.front().contains(expected)) << lines.front();
        const auto exported = exportTemplateLines(graphOf(g), u8"g");
        ASSERT_TRUE(exported.has_value());
        EXPECT_TRUE(narrow(exported->back().text).contains(expected)) << narrow(exported->back().text);
    };
    checkBoth("clip", "m 0 0 l 10 0 10 20 0 20", 1, "\\clip(0,0,10,20)");
    checkBoth("iclip", "m 10 20 l 5 20 0 20 0 0 10 0 10 20", 1, "\\iclip(0,0,10,20)");
    checkBoth("clip", "m 0 0 l 20 0 20 40 0 40", 2, "\\clip(0,0,10,20)");
    checkBoth("clip", "m 0 0 l 21 0 21 40 0 40", 2, "\\clip(2,m 0 0 l 21 0 21 40 0 40)");
    checkBoth("clip", "m 0 0 l 10 0 5 10", 1, "\\clip(m 0 0 l 10 0 5 10)");
    checkBoth("clip", "m 0 0 b 5 0 10 5 10 10 l 0 10", 1, "\\clip(m 0 0 b 5 0 10 5 10 10 l 0 10)");
    checkBoth("clip", "m 0 0 l 10 0 10 10 0 10 m 20 0 l 30 0 30 10 20 10", 1,
              "\\clip(m 0 0 l 10 0 10 10 0 10 m 20 0 l 30 0 30 10 20 10)");
}

TEST(NodeEffects, ConstantRectangleClipDrawingsWriteAsRectangles)
{
    const std::string tagGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "clip", "drawing": "m 4 8 l 40 8 40 28 4 28"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "c.tags", "to": "emit.tags"}]})";
    const auto tagLines = runOn(tagGraph);
    ASSERT_FALSE(tagLines.empty());
    EXPECT_TRUE(tagLines.front().contains("\\clip(4,8,40,28)")) << tagLines.front();
    const auto tagExp = exportTemplateLines(graphOf(tagGraph), u8"g");
    ASSERT_TRUE(tagExp.has_value());
    EXPECT_TRUE(narrow(tagExp->back().text).contains("\\clip(4,8,40,28)")) << narrow(tagExp->back().text);

    const std::string manyGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "m", "type": "tags.tags", "fields": {"tags": [
            {"tag": "iclip", "value": "m 2 6 l 32 6 32 26 2 26", "input": false}]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "m.tags", "to": "emit.tags"}]})";
    const auto manyLines = runOn(manyGraph);
    ASSERT_FALSE(manyLines.empty());
    EXPECT_TRUE(manyLines.front().contains("\\iclip(2,6,32,26)")) << manyLines.front();
    const auto manyExp = exportTemplateLines(graphOf(manyGraph), u8"g");
    ASSERT_TRUE(manyExp.has_value());
    EXPECT_TRUE(narrow(manyExp->back().text).contains("\\iclip(2,6,32,26)")) << narrow(manyExp->back().text);
}

TEST(NodeEffectExport, RandomAndParticlesEmitOneSingleLineCodeOnce)
{
    const std::string g = R"({"format": 1, "seed": 11, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "r", "type": "math.random", "fields": {"min": 1, "max": 9, "step": 1}},
        {"id": "t1", "type": "tags.tag", "fields": {"tag": "blur"}},
        {"id": "e1", "type": "output.emit", "fields": {"order": 0}},
        {"id": "p", "type": "units.particles", "fields": {"count": 4, "area": "ellipse", "width": 50, "height": 30}},
        {"id": "t2", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "e2", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "e1.units"}, {"from": "r.value", "to": "t1.value"}, {"from": "t1.tags", "to": "e1.tags"},
        {"from": "syl.units", "to": "p.units"}, {"from": "p.units", "to": "e2.units"},
        {"from": "p.position", "to": "t2.point"}, {"from": "t2.tags", "to": "e2.tags"}]})";
    const auto exported = exportTemplateLines(graphOf(g), u8"g");
    ASSERT_TRUE(exported.has_value());
    ASSERT_EQ(exported->size(), 3u);
    EXPECT_EQ((*exported)[0].effect, u8"code once");
    const std::string code = narrow((*exported)[0].text);
    EXPECT_FALSE(code.empty());
    EXPECT_EQ(code.find('\n'), std::string::npos);
    EXPECT_EQ(code.find('\r'), std::string::npos);
    EXPECT_TRUE(narrow((*exported)[1].text).contains("hk_rand("));
    EXPECT_EQ((*exported)[2].effect, u8"template syl noblank loop 4");
    EXPECT_TRUE(narrow((*exported)[2].text).contains("hk_particle("));
}

TEST(NodeEffectExport, ParticlesRefusesUnsupportedShapes)
{
    EXPECT_EQ(blockersOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p", "type": "units.particles", "fields": {"count": 0}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p.units"}, {"from": "p.units", "to": "emit.units"}]})"),
              std::vector<std::string>{"p"});
    EXPECT_EQ(blockersOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p", "type": "units.particles", "fields": {"count": 2.5}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p.units"}, {"from": "p.units", "to": "emit.units"}]})"),
              std::vector<std::string>{"p"});
    EXPECT_EQ(blockersOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p", "type": "units.particles", "fields": {"count": 3}},
        {"id": "hl", "type": "units.highlights"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p.units"}, {"from": "p.units", "to": "hl.units"},
                {"from": "hl.units", "to": "emit.units"}]})"),
              std::vector<std::string>{"p"});
    EXPECT_EQ(blockersOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p1", "type": "units.particles", "fields": {"count": 2}},
        {"id": "p2", "type": "units.particles", "fields": {"count": 3}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p1.units"}, {"from": "p1.units", "to": "p2.units"},
                {"from": "p2.units", "to": "emit.units"}]})"),
              std::vector<std::string>{"p1"});
    EXPECT_EQ(blockersOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p", "type": "units.particles", "fields": {"count": 2}},
        {"id": "t", "type": "tags.tag", "fields": {"tag": "blur"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p.units"}, {"from": "syl.units", "to": "emit.units"},
                {"from": "p.random", "to": "t.value"}, {"from": "t.tags", "to": "emit.tags"}]})"),
              std::vector<std::string>{"t"});
}

TEST(NodeEffectExport, TenPresetExportsStayByteIdentical)
{
    std::string dump;
    int count = 0;
    for (const NodeGraphPreset &p : nodeGraphPresets()) {
        if (p.templateFile.empty())
            continue;
        ++count;
        for (const auto format : {TemplateFormat::Stock, TemplateFormat::KaraOK}) {
            const auto exported = exportTemplateLines(graphOf(p.graph), u8"preset", format);
            ASSERT_TRUE(exported.has_value()) << p.templateFile;
            for (const TemplateLine &l : *exported) {
                EXPECT_NE(l.effect, u8"code once") << p.templateFile;
                dump += std::string(p.templateFile) + "|" + (format == TemplateFormat::KaraOK ? "K" : "S") + "|" +
                        std::to_string(l.layer) + "|" + narrow(l.effect) + "|" + narrow(l.text) + "\n";
            }
        }
    }
    EXPECT_EQ(count, 10);
    const std::string expected =
        "01-classic-fill.ass|S|0|template pre-line preset_emit|!retime(\"line\", (-300), 300)!{\\fad(300,300)\\k30}\n"
        "01-classic-fill.ass|S|0|template line preset_emit|{\\kf$kdur}\n"
        "01-classic-fill.ass|K|0|template line preset_emit|!retime(\"line\", (-300), 300)!{\\fad(300,300)\\k30}\n"
        "01-classic-fill.ass|K|0|template lsyl preset_emit|{\\kf$kdur}\n"
        "02-staggered-fade.ass|S|0|template syl noblank|!retime(\"line\", (-600), 400)!{\\an5\\pos($center,$middle)\\alpha&HFF&\\t(!(($i) * 40)!,!((($i) * 40) + 300)!,\\alpha&H00&)\\t(!(($start) + 600)!,!(($end) + 600)!,\\1c&H3CC8FF&)\\t(!(($ldur) + 600)!,!(($ldur) + 1000)!,\\alpha&HFF&)}\n"
        "02-staggered-fade.ass|K|0|template syl noblank|!retime(\"line\", (-600), 400)!{\\an5\\pos($center,$middle)\\alpha&HFF&\\t(!(($i) * 40)!,!((($i) * 40) + 300)!,\\alpha&H00&)\\t(!(($start) + 600)!,!(($end) + 600)!,\\1c&H3CC8FF&)\\t(!(($ldur) + 600)!,!(($ldur) + 1000)!,\\alpha&HFF&)}\n"
        "03-colour-sweep.ass|S|0|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)}\n"
        "03-colour-sweep.ass|S|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\1c&H40A0FF&\\3c&H10306A&\\clip($left,!(($top) - 20)!,$left,!(($bottom) + 20)!)\\t(!(($start) + 300)!,!(($end) + 300)!,\\clip($left,!(($top) - 20)!,$right,!(($bottom) + 20)!))}\n"
        "03-colour-sweep.ass|K|0|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)}\n"
        "03-colour-sweep.ass|K|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\1c&H40A0FF&\\3c&H10306A&\\clip($left,!(($top) - 20)!,$left,!(($bottom) + 20)!)\\t(!(($start) + 300)!,!(($end) + 300)!,\\clip($left,!(($top) - 20)!,$right,!(($bottom) + 20)!))}\n"
        "04-scale-pop.ass|S|0|template syl noblank|!retime(\"line\", (-200), 200)!{\\an5\\pos($center,$middle)\\fad(200,200)\\t(!(($start) + 200)!,!((($start) + 200) + math.floor((($dur) * 0.35)))!,\\fscx!math.floor(((orgline.styleref.scale_x * 13) / 10))!\\fscy!math.floor(((orgline.styleref.scale_y * 13) / 10))!\\1c&H80F0FF&)\\t(!((($start) + 200) + math.floor((($dur) * 0.35)))!,!(($end) + 200)!,\\fscx!orgline.styleref.scale_x!\\fscy!orgline.styleref.scale_y!)}\n"
        "04-scale-pop.ass|K|0|template syl noblank|!retime(\"line\", (-200), 200)!{\\an5\\pos($center,$middle)\\fad(200,200)\\t(!(($start) + 200)!,!((($start) + 200) + math.floor((($dur) * 0.35)))!,\\fscx!math.floor(((orgline.styleref.scale_x * 13) / 10))!\\fscy!math.floor(((orgline.styleref.scale_y * 13) / 10))!\\1c&H80F0FF&)\\t(!((($start) + 200) + math.floor((($dur) * 0.35)))!,!(($end) + 200)!,\\fscx!orgline.styleref.scale_x!\\fscy!orgline.styleref.scale_y!)}\n"
        "05-bounce.ass|S|0|template syl noblank|!retime(\"start2syl\", (-300), 0)!{\\an5\\pos($center,$middle)\\fad(300,0)}\n"
        "05-bounce.ass|S|0|template syl noblank|!retime(\"sylpct\", 0, 50)!{\\an5\\move($center,$middle,$center,!(($middle) - 16)!)\\1c&H70E8FF&}\n"
        "05-bounce.ass|S|0|template syl noblank|!retime(\"sylpct\", 50, 100)!{\\an5\\move($center,!(($middle) - 16)!,$center,$middle)\\1c&H70E8FF&}\n"
        "05-bounce.ass|S|0|template syl noblank|!retime(\"syl2end\", 0, 300)!{\\an5\\pos($center,$middle)\\1c&H70E8FF&\\fad(0,300)}\n"
        "05-bounce.ass|K|0|template syl noblank|!retime(\"start2syl\", (-300), 0)!{\\an5\\pos($center,$middle)\\fad(300,0)}\n"
        "05-bounce.ass|K|0|template syl noblank|!retime(\"sylpct\", 0, 50)!{\\an5\\move($center,$middle,$center,!(($middle) - 16)!)\\1c&H70E8FF&}\n"
        "05-bounce.ass|K|0|template syl noblank|!retime(\"sylpct\", 50, 100)!{\\an5\\move($center,!(($middle) - 16)!,$center,$middle)\\1c&H70E8FF&}\n"
        "05-bounce.ass|K|0|template syl noblank|!retime(\"syl2end\", 0, 300)!{\\an5\\pos($center,$middle)\\1c&H70E8FF&\\fad(0,300)}\n"
        "06-glow.ass|S|0|template syl noblank|!retime(\"syl\", 0, 400)!{\\an5\\pos($center,$middle)\\1a&HFF&\\bord5\\blur8\\3c&HFFB050&\\shad0\\fad(80,400)}\n"
        "06-glow.ass|S|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HFFE6B4&)}\n"
        "06-glow.ass|K|0|template syl noblank|!retime(\"syl\", 0, 400)!{\\an5\\pos($center,$middle)\\1a&HFF&\\bord5\\blur8\\3c&HFFB050&\\shad0\\fad(80,400)}\n"
        "06-glow.ass|K|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HFFE6B4&)}\n"
        "07-sparkles.ass|S|0|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HC0F8FF&)}\n"
        "07-sparkles.ass|S|1|template syl noblank notext loop 8|!retime(\"syl\", 0, 600)!{\\an5\\move($center,$middle,!(($center) + math.floor(((({42, 30, 0, (-30), (-42), (-30), 0, 30})[(math.floor(j) - 1) % 8 + 1] * ((((($i) * 3) + (j * 2)) % 5) + 6)) / 10)))!,!(($middle) + math.floor(((({0, (-30), (-42), (-30), 0, 30, 42, 30})[(math.floor(j) - 1) % 8 + 1] * ((((($i) * 3) + (j * 2)) % 5) + 6)) / 10)))!)\\bord0\\shad0\\blur0.6\\1c&HC0F8FF&\\fad(0,450)\\p1}m 0 -5 l 5 0 0 5 -5 0\n"
        "07-sparkles.ass|K|0|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HC0F8FF&)}\n"
        "07-sparkles.ass|K|1|template syl noblank notext loop 8|!retime(\"syl\", 0, 600)!{\\an5\\move($center,$middle,!(($center) + math.floor(((({42, 30, 0, (-30), (-42), (-30), 0, 30})[(math.floor(j) - 1) % 8 + 1] * ((((($i) * 3) + (j * 2)) % 5) + 6)) / 10)))!,!(($middle) + math.floor(((({0, (-30), (-42), (-30), 0, 30, 42, 30})[(math.floor(j) - 1) % 8 + 1] * ((((($i) * 3) + (j * 2)) % 5) + 6)) / 10)))!)\\bord0\\shad0\\blur0.6\\1c&HC0F8FF&\\fad(0,450)\\p1}m 0 -5 l 5 0 0 5 -5 0\n"
        "08-echo.ass|S|0|template syl noblank|!retime(\"syl\", 0, 500)!{\\an5\\pos($center,$middle)\\1c&HFFFFFF&\\3c&HFFB050&\\t(0,!(($dur) + 500)!,\\fscx!math.floor(((orgline.styleref.scale_x * 18) / 10))!\\fscy!math.floor(((orgline.styleref.scale_y * 18) / 10))!\\alpha&HFF&)}\n"
        "08-echo.ass|S|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HFFE6B4&)}\n"
        "08-echo.ass|K|0|template syl noblank|!retime(\"syl\", 0, 500)!{\\an5\\pos($center,$middle)\\1c&HFFFFFF&\\3c&HFFB050&\\t(0,!(($dur) + 500)!,\\fscx!math.floor(((orgline.styleref.scale_x * 18) / 10))!\\fscy!math.floor(((orgline.styleref.scale_y * 18) / 10))!\\alpha&HFF&)}\n"
        "08-echo.ass|K|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HFFE6B4&)}\n"
        "09-falling-letters.ass|S|0|template syl noblank char|!retime(\"line\", (-800), 300)!{\\an5\\move($center,!(($middle) - 40)!,$center,$middle,!(($left) - ($lleft))!,!((($left) - ($lleft)) + 250)!)\\alpha&HFF&\\t(!(($left) - ($lleft))!,!((($left) - ($lleft)) + 250)!,\\alpha&H00&)\\t(!(($start) + 800)!,!(($end) + 800)!,\\1c&H90E0A0&)\\fad(0,300)}\n"
        "09-falling-letters.ass|K|0|template char noblank|!retime(\"line\", (-800), 300)!{\\an5\\move($center,!(($middle) - 40)!,$center,$middle,!(($left) - ($lleft))!,!((($left) - ($lleft)) + 250)!)\\alpha&HFF&\\t(!(($left) - ($lleft))!,!((($left) - ($lleft)) + 250)!,\\alpha&H00&)\\t(!(($start) + 800)!,!(($end) + 800)!,\\1c&H90E0A0&)\\fad(0,300)}\n"
        "10-palette.ass|S|0|template pre-line preset_emit|!retime(\"line\", (-300), 300)!{\\fad(300,300)\\1c!({\"&H3CB4FF&\", \"&HFF8C50&\", \"&H78DC64&\", \"&HC878FF&\"})[(math.floor((($li) + 1)) - 1) % 4 + 1]!\\k30}\n"
        "10-palette.ass|S|0|template line preset_emit|{\\kf$kdur}\n"
        "10-palette.ass|K|0|template line preset_emit|!retime(\"line\", (-300), 300)!{\\fad(300,300)\\1c!({\"&H3CB4FF&\", \"&HFF8C50&\", \"&H78DC64&\", \"&HC878FF&\"})[(math.floor((($li) + 1)) - 1) % 4 + 1]!\\k30}\n"
        "10-palette.ass|K|0|template lsyl preset_emit|{\\kf$kdur}\n";
    EXPECT_EQ(dump, expected);
}

TEST(NodeEffects, GraphsWithoutBuildKeepTheirOutput)
{
    const auto lines = runOn(kClassicFill);
    ASSERT_EQ(lines.size(), 3u);
    EXPECT_EQ(lines[0], "Dialogue: 0,0:00:00.70,0:00:04.30,Romaji,,0,0,0,fx g,{\\fad(300,300)\\k30}{\\kf40}ki{\\kf35}ra{\\kf0} {\\kf45}ki{\\kf30}ra {\\kf60}hi{\\kf50}ka{\\kf40}ru");
}

TEST(NodeEffects, BuildGathersPiecesPerLineAndPerUnit)
{
    const auto buildGraph = [](std::string_view per, std::string_view unitText, int repeatCount = 1) {
        return R"({"format": 1, "nodes": [
            {"id": "syl", "type": "units.for_each"},
            {"id": "rep", "type": "units.repeat", "fields": {"count": )" + std::to_string(repeatCount) + R"(}},
            {"id": "k", "type": "tags.tag", "fields": {"tag": "b", "value": 1}},
            {"id": "fade", "type": "tags.fade", "fields": {"fade_in": 100, "fade_out": 200}},
            {"id": "build", "type": "output.build", "fields": {"per": ")" + std::string(per) + R"("}},
            {"id": "emit", "type": "output.emit", "fields": {"unit_text": ")" + std::string(unitText) + R"("}}],
          "wires": [
            {"from": "syl.units", "to": "rep.units"},
            {"from": "rep.units", "to": "build.units"},
            {"from": "k.tags", "to": "build.tags"},
            {"from": "build.units", "to": "emit.units"},
            {"from": "fade.tags", "to": "emit.tags"}]})";
    };

    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(buildGraph("line", "stripped")))));
    static FakeMeasure measure;
    NodeEffectOptions options;
    options.measure = &measure;
    const auto run = runDocumentGraph(doc, graphLineOf(doc, u8"g"), options);
    ASSERT_TRUE(run);
    ASSERT_EQ(run->lines.size(), 3u);
    EXPECT_EQ(narrow(run->lines[0].text), "{\\fad(100,200)}{\\b1}ki{\\b1}ra{\\b1}ki{\\b1}ra {\\b1}hi{\\b1}ka{\\b1}ru");
    EXPECT_EQ(run->lines[0].start.value.microseconds(), 1'000'000);
    EXPECT_EQ(run->lines[0].end.value.microseconds(), 4'000'000);

    const auto noneLines = runOn(buildGraph("line", "none"));
    ASSERT_EQ(noneLines.size(), 3u);
    EXPECT_EQ(noneLines[0], "Dialogue: 0,0:00:01.00,0:00:04.00,Romaji,,0,0,0,fx g,{\\fad(100,200)}{\\b1}{\\b1}{\\b1}{\\b1}{\\b1}{\\b1}{\\b1}");

    const auto perUnitDoc = fixtureWith(commentLine("graph g", graphText(graphOf(buildGraph("unit", "stripped", 2)))));
    const auto perUnitRun = runDocumentGraph(perUnitDoc, graphLineOf(perUnitDoc, u8"g"), options);
    ASSERT_TRUE(perUnitRun);
    ASSERT_EQ(perUnitRun->lines.size(), 17u);
    EXPECT_EQ(narrow(perUnitRun->lines[0].text), "{\\fad(100,200)}{\\b1}ki{\\b1}ki");
    EXPECT_EQ(perUnitRun->lines[0].start.value.microseconds(), 1'000'000);
    EXPECT_EQ(perUnitRun->lines[0].end.value.microseconds(), 1'400'000);
    EXPECT_EQ(narrow(perUnitRun->lines[1].text), "{\\fad(100,200)}{\\b1}ra{\\b1}ra");
    EXPECT_EQ(perUnitRun->lines[1].start.value.microseconds(), 1'400'000);
    EXPECT_EQ(perUnitRun->lines[1].end.value.microseconds(), 1'750'000);

    const auto emptyLines = runOn(buildGraph("line", "stripped", 0));
    EXPECT_TRUE(emptyLines.empty());
}

TEST(NodeEffects, BuildDrawingPiecesWrapInPAndCloseWithP0)
{
    const std::string graph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "shape", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 4 0 4 4 0 4", "scale": 2}},
        {"id": "col", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#FF0000"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "col.tags", "to": "build.tags"},
        {"from": "shape.drawing", "to": "build.drawing"},
        {"from": "build.units", "to": "emit.units"}]})";
    const auto lines = runOn(graph);
    ASSERT_EQ(lines.size(), 3u);
    const std::string piece = "{\\1c&H0000FF&\\p2}m 0 0 l 4 0 4 4 0 4{\\p0}";
    std::string expected = "Dialogue: 0,0:00:01.00,0:00:04.00,Romaji,,0,0,0,fx g,";
    for (int i = 0; i < 7; ++i)
        expected += piece;
    EXPECT_EQ(lines[0], expected);
}

TEST(NodeEffects, BuildPieceStartAndEndFeedTransformMeasuredFromRoundedStart)
{
    const std::string graph = R"({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "frames", "type": "units.frames", "fields": {"start": 1015, "end": 1095, "step": 40}},
        {"id": "a", "type": "tags.tag", "fields": {"tag": "alpha", "alpha": 255}},
        {"id": "tr", "type": "tags.transform", "fields": {"timed": true}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "frames.units"},
        {"from": "frames.units", "to": "build.units"},
        {"from": "a.tags", "to": "tr.tags"},
        {"from": "build.piece_start", "to": "tr.t1"},
        {"from": "build.piece_end", "to": "tr.t2"},
        {"from": "tr.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]})";
    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(graph))));
    static FakeMeasure measure;
    NodeEffectOptions options;
    options.measure = &measure;
    const auto run = runDocumentGraph(doc, graphLineOf(doc, u8"g"), options);
    ASSERT_TRUE(run);
    ASSERT_EQ(run->lines.size(), 3u);
    EXPECT_EQ(run->lines[0].start.value.microseconds(), 1'010'000);
    EXPECT_EQ(run->lines[0].end.value.microseconds(), 1'090'000);
    EXPECT_EQ(narrow(run->lines[0].text),
              "{\\t(5,45,\\alpha&HFF&)}kira kira hikaru{\\t(45,85,\\alpha&HFF&)}kira kira hikaru");
}

TEST(NodeEffects, BuildScopeAndSeedControlRandomAndParticles)
{
    const auto graphWith = [](std::string_view per, std::string_view buildScope, std::string_view randScope,
                              int buildSeed = 0) {
        return R"({"format": 1, "seed": 7, "nodes": [
            {"id": "syl", "type": "units.for_each"},
            {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
            {"id": "r", "type": "math.random", "fields": {"min": 0, "max": 1000, "scope": ")" + std::string(randScope) +
               R"("}},
            {"id": "tag", "type": "tags.tag", "fields": {"tag": "fscx"}},
            {"id": "build", "type": "output.build", "fields": {"per": ")" + std::string(per) + R"(", "scope": ")" +
               std::string(buildScope) + R"(", "seed": )" + std::to_string(buildSeed) + R"(}},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "syl.units", "to": "rep.units"},
            {"from": "rep.units", "to": "build.units"},
            {"from": "r.value", "to": "tag.value"},
            {"from": "tag.tags", "to": "build.tags"},
            {"from": "build.units", "to": "emit.units"}]})";
    };
    const auto uniqueNumbers = [](const std::vector<std::string> &lines) {
        std::set<std::string> seen;
        constexpr std::string_view kPrefix = "\\fscx";
        for (const std::string &l : lines) {
            for (std::size_t pos = 0; (pos = l.find(kPrefix, pos)) != std::string::npos;) {
                pos += kPrefix.size();
                const std::size_t end = l.find('}', pos);
                if (end != std::string::npos)
                    seen.insert(l.substr(pos, end - pos));
            }
        }
        return seen;
    };

    EXPECT_EQ(uniqueNumbers(runOn(graphWith("line", "graph", "element"))).size(), 1u);
    EXPECT_EQ(uniqueNumbers(runOn(graphWith("line", "line", "element"))).size(), 3u);
    EXPECT_EQ(uniqueNumbers(runOn(graphWith("line", "unit", "element"))).size(), 17u);
    EXPECT_EQ(uniqueNumbers(runOn(graphWith("line", "element", "element"))).size(), 34u);
    EXPECT_EQ(uniqueNumbers(runOn(graphWith("unit", "line", "element"))).size(), 17u);
    EXPECT_EQ(runOn(graphWith("unit", "line", "element")), runOn(graphWith("unit", "unit", "element")));
    EXPECT_EQ(uniqueNumbers(runOn(graphWith("line", "graph", "unit"))).size(), 17u);
    EXPECT_EQ(uniqueNumbers(runOn(graphWith("line", "element", "line"))).size(), 3u);

    const std::string twoBuilds = R"({"format": 1, "seed": 7, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "r", "type": "math.random", "fields": {"min": 0, "max": 1000, "scope": "line"}},
        {"id": "tag", "type": "tags.tag", "fields": {"tag": "fscx"}},
        {"id": "b1", "type": "output.build", "fields": {"seed": 1}},
        {"id": "b2", "type": "output.build", "fields": {"seed": 2}},
        {"id": "e1", "type": "output.emit", "fields": {"order": 0}},
        {"id": "e2", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "b1.units"}, {"from": "tag.tags", "to": "b1.tags"},
        {"from": "syl.units", "to": "b2.units"}, {"from": "tag.tags", "to": "b2.tags"},
        {"from": "r.value", "to": "tag.value"},
        {"from": "b1.units", "to": "e1.units"}, {"from": "b2.units", "to": "e2.units"}]})";
    const auto dual = runOn(twoBuilds);
    ASSERT_EQ(dual.size(), 6u);
    EXPECT_NE(dual[0], dual[1]);
    EXPECT_NE(runOn(graphWith("line", "line", "graph", 1)), runOn(graphWith("line", "line", "graph", 2)));

    const auto particleBuild = [](std::string_view scopeName, int seed) {
        return R"({"format": 1, "seed": 5, "nodes": [
            {"id": "syl", "type": "units.for_each"},
            {"id": "spark", "type": "units.particles", "fields": {"count": 2, "width": 40, "height": 20, "scope": "element"}},
            {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
            {"id": "build", "type": "output.build", "fields": {"per": "line", "scope": ")" + std::string(scopeName) +
               R"(", "seed": )" + std::to_string(seed) + R"(}},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "syl.units", "to": "spark.units"}, {"from": "spark.offset", "to": "pos.point"},
            {"from": "spark.units", "to": "build.units"}, {"from": "pos.tags", "to": "build.tags"},
            {"from": "build.units", "to": "emit.units"}]})";
    };
    const auto pGraph0 = runOn(particleBuild("graph", 0));
    const auto pGraph1 = runOn(particleBuild("graph", 1));
    ASSERT_EQ(pGraph0.size(), 3u);
    EXPECT_NE(pGraph0, pGraph1);
    const std::string firstPos = between(pGraph0[0], "\\pos(", ')');
    EXPECT_EQ(firstPos, between(pGraph0[1], "\\pos(", ')'));
}

TEST(NodeEffects, BypassedBuildPassesUnitsThrough)
{
    const std::string graph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "build", "type": "output.build", "bypass": true},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"}]})";
    EXPECT_EQ(runOn(graph).size(), 17u);
}

TEST(NodeEffects, BuildValidationAndTemplateExportRefusal)
{
    const auto hasMessage = [](const std::vector<GraphProblem> &problems, std::string_view sub) {
        return std::ranges::any_of(problems, [&](const GraphProblem &p) { return p.message.contains(sub); });
    };

    const NodeGraph unwired = graphOf(R"({"format": 1, "nodes": [
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "build.units", "to": "emit.units"}]})");
    EXPECT_TRUE(hasMessage(validateGraph(unwired), "needs units wired in"));

    const NodeGraph outsidePieceTime = graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"},
        {"from": "build.piece_start", "to": "emit.start"}]})");
    EXPECT_TRUE(hasMessage(validateGraph(outsidePieceTime), "outside its units"));

    const NodeGraph collapsedLoop = graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "rep.units"},
        {"from": "rep.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"},
        {"from": "rep.j", "to": "emit.layer"}]})");
    EXPECT_TRUE(hasMessage(validateGraph(collapsedLoop), "outside its units"));

    const NodeGraph unitLoop = graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "frames", "type": "units.frames", "fields": {"step": 40}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "frames.units"},
        {"from": "frames.units", "to": "build.units"},
        {"from": "build.piece_start", "to": "frames.start"},
        {"from": "build.units", "to": "emit.units"}]})");
    EXPECT_TRUE(hasMessage(validateGraph(unitLoop), "loop"));

    const NodeGraph buildOutputLoop = graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "t", "type": "tags.tag", "fields": {"tag": "b"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "rep.units"},
        {"from": "rep.j", "to": "t.value"},
        {"from": "t.tags", "to": "build.tags"},
        {"from": "rep.units", "to": "emit.units"}]})");
    EXPECT_TRUE(hasMessage(validateGraph(buildOutputLoop), "loop"));

    const NodeGraph valid = graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"}]})");
    EXPECT_TRUE(validateGraph(valid).empty());
    EXPECT_TRUE(exportTemplateLines(valid, u8"g").has_value());
}

TEST(NodeEffects, BuildRunsLuaNodeUpstreamPerPiece)
{
    struct EchoLua : LuaNodePort {
        std::expected<std::vector<std::vector<NodeValue>>, Failure> run(const Call &call) override
        {
            std::vector<std::vector<NodeValue>> out;
            for (const auto &row : call.rows)
                out.push_back({std::to_string(static_cast<int>(std::get<double>(row.front()))) + ":"});
            return out;
        }
    };
    EchoLua lua;
    NodeEffectOptions options;
    options.trustLua = true;
    options.lua = &lua;
    const std::string graph = R"json({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "code", "type": "lua.code", "fields": {
            "code": "out = tostring(t)",
            "inputs": [{"name": "t", "type": "Time"}],
            "outputs": [{"name": "out", "type": "Text"}]}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.piece_start", "to": "code.t"},
        {"from": "code.out", "to": "build.text"},
        {"from": "build.units", "to": "emit.units"}]})json";
    const auto lines = runOn(graph, options);
    ASSERT_EQ(lines.size(), 3u);
    EXPECT_EQ(lines[0], "Dialogue: 0,0:00:01.00,0:00:04.00,Romaji,,0,0,0,fx g,0:400:750:1200:1500:2100:2600:");
}

TEST(NodeEffects, MovePiecesPointPathTimingColourAndLayoutOffset)
{
    const auto graphWith = [](std::string_view timing, bool timed = false) {
        return R"json({"format": 1, "nodes": [
            {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
            {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
            {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 7}},
            {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [100, 200]}},
            {"id": "col", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#00FF00"}},
            {"id": "alpha", "type": "tags.tag", "fields": {"tag": "1a", "alpha": 64}},
            {"id": "mv", "type": "tags.move", "fields": {
                "mode": "pieces",
                "path": "100, 200, 110, 200, 200, 200",
                "timing": ")json" + std::string(timing) + R"json(",
                "timed": )json" + std::string(timed ? "true" : "false") + R"json(,
                "t1": 200, "t2": 1200}},
            {"id": "txt", "type": "values.text", "fields": {"value": "AB"}},
            {"id": "build", "type": "output.build"},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "line.units", "to": "rep.units"},
            {"from": "rep.units", "to": "build.units"},
            {"from": "col.tags", "to": "alpha.before"},
            {"from": "alpha.tags", "to": "mv.before"},
            {"from": "mv.tags", "to": "build.tags"},
            {"from": "txt.value", "to": "build.text"},
            {"from": "an.tags", "to": "pos.before"},
            {"from": "pos.tags", "to": "emit.tags"},
            {"from": "build.units", "to": "emit.units"}]})json";
    };

    const auto byLength = runOn(graphWith("by_length", true));
    ASSERT_EQ(byLength.size(), 3u);
    EXPECT_NE(byLength[0].find("\\1a&HFF&\\3a&HFF&\\bord0\\4c&H00FF00&\\4a&H40&"), std::string::npos) << byLength[0];
    EXPECT_NE(byLength[0].find("\\t(200,300,\\xshad"), std::string::npos) << byLength[0];
    EXPECT_NE(byLength[0].find("\\t(300,1200,\\xshad"), std::string::npos) << byLength[0];

    const auto even = runOn(graphWith("even", true));
    ASSERT_EQ(even.size(), 3u);
    EXPECT_NE(even[0].find("\\t(200,700,\\xshad"), std::string::npos) << even[0];
    EXPECT_NE(even[0].find("\\t(700,1200,\\xshad"), std::string::npos) << even[0];

    const std::size_t firstX = byLength[0].find("\\xshad");
    const std::size_t secondPiece = byLength[0].find("}AB{", firstX);
    ASSERT_NE(secondPiece, std::string::npos) << byLength[0];
    const std::size_t secondX = byLength[0].find("\\xshad", secondPiece);
    ASSERT_NE(secondX, std::string::npos) << byLength[0];
    const double x0 = std::stod(byLength[0].substr(firstX + 6));
    const double x1 = std::stod(byLength[0].substr(secondX + 6));
    EXPECT_DOUBLE_EQ(x0, 0.0);
    EXPECT_LT(x1, x0);

    const std::string drawingGraph = R"json({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 7}},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [100, 200]}},
        {"id": "shape", "type": "drawings.shape", "fields": {"shape": "m 10 20 l 30 20 30 40 10 40", "scale": 1}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "110, 220, 210, 220"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "shape.drawing", "to": "build.drawing"},
        {"from": "an.tags", "to": "pos.before"},
        {"from": "pos.tags", "to": "emit.tags"},
        {"from": "build.units", "to": "emit.units"}]})json";
    const auto drawingLines = runOn(drawingGraph);
    ASSERT_EQ(drawingLines.size(), 3u);
    EXPECT_NE(drawingLines[0].find("\\xshad0\\yshad0\\t(0,3000,\\xshad100\\yshad0)\\p1}m 10 20"), std::string::npos)
        << drawingLines[0];
}

TEST(NodeEffects, MovePiecesConflictsOutsideBuildValidationAndExport)
{
    const auto hasProblem = [](const std::vector<NodeEffectProblem> &problems, std::string_view sub) {
        return std::ranges::any_of(problems, [&](const NodeEffectProblem &p) { return p.message.contains(sub); });
    };
    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(R"json({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "bord", "type": "tags.tag", "fields": {"tag": "bord", "value": 2}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "build.units"},
        {"from": "bord.tags", "to": "mv.before"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]})json"))));
    static FakeMeasure measure;
    NodeEffectOptions options;
    options.measure = &measure;
    const auto conflictRun = runDocumentGraph(doc, graphLineOf(doc, u8"g"), options);
    ASSERT_TRUE(conflictRun);
    EXPECT_TRUE(hasProblem(conflictRun->problems, "moves pieces through their shadow, so a piece can't have its own border or shadow"));

    const core::Document outsideDoc = fixtureWith(commentLine("graph g", graphText(graphOf(R"json({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "emit.units"},
        {"from": "mv.tags", "to": "emit.tags"}]})json"))));
    const auto outsideRun = runDocumentGraph(outsideDoc, graphLineOf(outsideDoc, u8"g"), options);
    ASSERT_TRUE(outsideRun);
    EXPECT_TRUE(hasProblem(outsideRun->problems, "moves pieces only inside a Build"));

    const NodeGraph badPath = graphOf(R"json({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]})json");
    EXPECT_FALSE(validateGraph(badPath).empty());

    const NodeGraph goodPath = graphOf(R"json({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "emit.units"},
        {"from": "mv.tags", "to": "emit.tags"}]})json");
    EXPECT_TRUE(validateGraph(goodPath).empty());
    const auto exported = exportTemplateLines(goodPath, u8"g");
    EXPECT_FALSE(exported.has_value());
}

TEST(NodeEffects, MovePiecesLuaPathRespectsTrustAndBatchesPerBuild)
{
    struct MoveLua : LuaNodePort {
        int batchCalls = 0;
        std::expected<std::vector<std::vector<NodeValue>>, Failure> run(const Call &call) override
        {
            if (call.rows.empty())
                return std::vector<std::vector<NodeValue>>{};
            ++batchCalls;
            std::vector<std::vector<NodeValue>> out;
            out.reserve(call.rows.size());
            for (const auto &row : call.rows) {
                const double t = std::get<double>(row[0]);
                const double idx = std::get<double>(row[1]);
                out.push_back({100.0 + t * 50.0 + idx * 10.0, 200.0});
            }
            return out;
        }
    };
    const std::string graph = R"json({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path_expression": "u.x + t * 50, u.y"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]})json";
    const core::Document doc = fixtureWith(commentLine("graph g", graphText(graphOf(graph))));

    MoveLua lua;
    static FakeMeasure measure;
    NodeEffectOptions untrusted;
    untrusted.measure = &measure;
    untrusted.trustLua = false;
    untrusted.lua = &lua;
    const auto blocked = runDocumentGraph(doc, graphLineOf(doc, u8"g"), untrusted);
    ASSERT_TRUE(blocked);
    EXPECT_FALSE(blocked->ran);
    ASSERT_EQ(blocked->problems.size(), 1u);
    EXPECT_EQ(blocked->problems[0].node, "mv");
    EXPECT_EQ(blocked->problems[0].message, "runs only once you trust this Document's Lua");
    EXPECT_EQ(lua.batchCalls, 0);

    NodeEffectOptions trusted;
    trusted.trustLua = true;
    trusted.lua = &lua;
    const NodeEffectRun ok = runGraph(doc, u8"g", trusted);
    EXPECT_TRUE(ok.ran);
    EXPECT_TRUE(ok.problems.empty());
    ASSERT_EQ(ok.lines.size(), 3u);
    EXPECT_EQ(lua.batchCalls, 3);
    EXPECT_NE(narrow(ok.lines[0].text).find("\\1a&HFF&\\3a&HFF&\\bord0\\4c"), std::string::npos);
    EXPECT_NE(narrow(ok.lines[0].text).find("\\t("), std::string::npos);
}

TEST(NodeEffectsArray, RelativeRotatesAndScalesOffsetsAndAddsRotationToAngle)
{
    const auto arrayGraph = [](std::string_view extra) {
        return R"({"format": 1, "nodes": [
            {"id": "syl", "type": "units.for_each"},
            {"id": "arr", "type": "units.array", "fields": {"shape": "grid", "columns": 3, "rows": 1, "spacing": [40, 0])" +
               std::string(extra) + R"(}},
            {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
            {"id": "rot", "type": "tags.tag", "fields": {"tag": "frz"}},
            {"id": "emit", "type": "output.emit"}],
          "wires": [
            {"from": "syl.units", "to": "arr.units"}, {"from": "arr.offset", "to": "pos.point"},
            {"from": "pos.tags", "to": "rot.before"}, {"from": "arr.angle", "to": "rot.value"},
            {"from": "arr.units", "to": "emit.units"}, {"from": "rot.tags", "to": "emit.tags"}]})";
    };
    const auto plain = runOn(arrayGraph(""));
    ASSERT_GE(plain.size(), 3u);
    EXPECT_TRUE(plain[0].contains("\\pos(-40,0)\\frz0")) << plain[0];
    EXPECT_TRUE(plain[1].contains("\\pos(0,0)\\frz0")) << plain[1];
    EXPECT_TRUE(plain[2].contains("\\pos(40,0)\\frz0")) << plain[2];

    const auto rel = runOn(arrayGraph(R"(, "relative": true, "rotation": 90, "scale": 50)"));
    ASSERT_GE(rel.size(), 3u);
    EXPECT_TRUE(rel[0].contains("\\pos(0,20)\\frz90")) << rel[0];
    EXPECT_TRUE(rel[1].contains("\\pos(0,0)\\frz90")) << rel[1];
    EXPECT_TRUE(rel[2].contains("\\pos(0,-20)\\frz90")) << rel[2];
    EXPECT_FALSE(rel[0].contains("\\org"));
    EXPECT_FALSE(exportTemplateLines(graphOf(arrayGraph(R"(, "relative": true)")), u8"g").has_value());
}

TEST(NodeEffects, RelativeMoveRotatesAndScalesOffsetsInEngineAndExport)
{
    const std::string constantGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "m", "type": "tags.move", "fields": {"from": [0, 0], "to": [10, 0], "relative": true, "rotation": 90, "scale": 200}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"}, {"from": "m.tags", "to": "emit.tags"}]})";
    const auto lines = runOn(constantGraph);
    ASSERT_GE(lines.size(), 2u);
    const auto p0 = numbersAfter(lines[0], "\\move");
    const auto p1 = numbersAfter(lines[1], "\\move");
    ASSERT_EQ(p0.size(), 4u);
    ASSERT_EQ(p1.size(), 4u);
    EXPECT_DOUBLE_EQ(p0[2], p0[0]);
    EXPECT_DOUBLE_EQ(p0[3], p0[1] - 20);
    EXPECT_NE(p0[0], p1[0]);
    EXPECT_DOUBLE_EQ(p1[2], p1[0]);
    EXPECT_DOUBLE_EQ(p1[3], p1[1] - 20);

    const auto exported = exportTemplateLines(graphOf(constantGraph), u8"g");
    ASSERT_TRUE(exported.has_value());
    EXPECT_TRUE(narrow(exported->back().text).contains("\\move($x,$y,$x,!$y - 20!)")) << narrow(exported->back().text);

    const std::string dynamicGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "info", "type": "units.info"},
        {"id": "deg", "type": "math.calculate", "fields": {"op": "multiply", "b": 90}},
        {"id": "m", "type": "tags.move", "fields": {"from": [0, 0], "to": [10, 0], "relative": true, "scale": 100}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "info.i", "to": "deg.a"}, {"from": "deg.result", "to": "m.rotation"},
        {"from": "syl.units", "to": "emit.units"}, {"from": "m.tags", "to": "emit.tags"}]})";
    const auto dynLines = runOn(dynamicGraph);
    ASSERT_GE(dynLines.size(), 2u);
    const auto d0 = numbersAfter(dynLines[0], "\\move");
    const auto d1 = numbersAfter(dynLines[1], "\\move");
    ASSERT_EQ(d0.size(), 4u);
    ASSERT_EQ(d1.size(), 4u);
    EXPECT_DOUBLE_EQ(d0[2], d0[0]);
    EXPECT_DOUBLE_EQ(d0[3], d0[1] - 10);
    EXPECT_DOUBLE_EQ(d1[2], d1[0] - 10);
    EXPECT_DOUBLE_EQ(d1[3], d1[1]);

    const auto dynExport = exportTemplateLines(graphOf(dynamicGraph), u8"g");
    ASSERT_TRUE(dynExport.has_value());
    const std::string dynText = narrow(dynExport->back().text);
    EXPECT_TRUE(dynText.contains("$x") && dynText.contains("$y") && dynText.contains("math.cos") && dynText.contains("math.sin"))
        << dynText;
}

TEST(NodeEffectsSourceTags, KeepTagsCarriesFirstBlockAndInlineTagsAndGraphWins)
{
    const std::string ass =
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        "Style: Default,Arial,40,&H100000FF,&H2000FF00,&H30FF0000,&H40112233,0,0,0,0,110,90,0,15,1,2,1,2,10,10,10,1\n\n"
        "[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\pos(100,200)\\1c&H0000FF&\\fad(100,100)\\clip(0,0,50,50)\\clip(m 0 0 l 20 0 20 20 0 20)\\t(0,300,\\fs60\\1c&HFF0000&)\\t(0,200,\\1c&H00FF00&)\\k40}ki{\\k35\\b1}r{\\i1}a\n";
    const core::Document doc = load(ass);
    FakeMeasure measure;
    NodeEffectOptions opts;
    opts.measure = &measure;

    const auto runGraph = [&](std::string_view json) {
        const NodeEffectRun r = runNodeEffect(doc, u8"g", u8"Default", graphOf(json), opts);
        EXPECT_TRUE(r.ran);
        EXPECT_TRUE(r.problems.empty());
        std::vector<std::string> out;
        for (const core::LineRecord &l : r.lines)
            out.push_back(narrow(l.text));
        return out;
    };

    const std::string offGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "keep_tags": false}},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#EFCDAB"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"}, {"from": "c.tags", "to": "emit.tags"}]})";
    const auto offLines = runGraph(offGraph);
    ASSERT_EQ(offLines.size(), 2u);
    EXPECT_EQ(offLines[0], "{\\1c&HABCDEF&}ki");
    EXPECT_EQ(offLines[1], "{\\1c&HABCDEF&}ra");

    const std::string onGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "keep_tags": true}},
        {"id": "m", "type": "tags.move", "fields": {"from": [10, 20], "to": [30, 40]}},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#EFCDAB"}},
        {"id": "f", "type": "tags.tag", "fields": {"tag": "fade", "fade": [0, 255, 0, 0, 100, 200, 300]}},
        {"id": "cl", "type": "tags.tag", "fields": {"tag": "iclip", "drawing": "m 1 2 l 3 2 3 4 1 4"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "m.tags", "to": "c.before"}, {"from": "c.tags", "to": "f.before"},
        {"from": "f.tags", "to": "cl.before"}, {"from": "cl.tags", "to": "emit.tags"}]})";
    const auto onLines = runGraph(onGraph);
    ASSERT_EQ(onLines.size(), 2u);
    EXPECT_EQ(onLines[0],
              "{\\clip(m 0 0 l 20 0 20 20 0 20)\\t(0,300,\\fs60)\\move(10,20,30,40)\\1c&HABCDEF&\\fade(0,255,0,0,100,200,300)\\iclip(1,2,3,4)}ki");
    EXPECT_EQ(onLines[1],
              "{\\clip(m 0 0 l 20 0 20 20 0 20)\\t(0,300,\\fs60)\\b1\\i1\\move(10,20,30,40)\\1c&HABCDEF&\\fade(0,255,0,0,100,200,300)\\iclip(1,2,3,4)}ra");

    const std::string charGraph = R"({"format": 1, "nodes": [
        {"id": "ch", "type": "units.for_each", "fields": {"unit": "char", "keep_tags": true}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "ch.units", "to": "emit.units"}]})";
    const auto charLines = runGraph(charGraph);
    ASSERT_EQ(charLines.size(), 4u);
    EXPECT_TRUE(charLines[2].contains("\\b1") && !charLines[2].contains("\\i1")) << charLines[2];
    EXPECT_TRUE(charLines[3].contains("\\b1\\i1")) << charLines[3];
}

TEST(NodeEffectsSourceTags, SourceTagsNodeReadsOverridesAndFallsBackToStyle)
{
    const std::string ass =
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        "Style: Default,Arial,40,&H100000FF,&H2000FF00,&H30FF0000,&H40112233,0,0,0,0,110,90,0,15,1,2,1,2,10,10,10,1\n\n"
        "[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\pos(120,240)\\org(150,250)\\1c&H010203&\\2c&H040506&\\3c&H070809&\\4c&H0A0B0C&\\alpha&H50&\\1a&H20&\\fs55\\fscx120\\fscy80\\frz30\\an7\\k40}ki{\\k35\\1c&HAA00BB&}ra\n"
        "Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,{\\move(50,60,70,80)\\k50}go\n"
        "Dialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,{\\k50}plain\n";
    const core::Document doc = load(ass);
    FakeMeasure measure;
    NodeValueTrace trace;
    NodeEffectOptions opts;
    opts.measure = &measure;

    const std::string graph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "src", "type": "units.source_tags"},
        {"id": "p", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "o", "type": "tags.tag", "fields": {"tag": "org"}},
        {"id": "c1", "type": "tags.tag", "fields": {"tag": "1c"}},
        {"id": "c2", "type": "tags.tag", "fields": {"tag": "2c"}},
        {"id": "c3", "type": "tags.tag", "fields": {"tag": "3c"}},
        {"id": "c4", "type": "tags.tag", "fields": {"tag": "4c"}},
        {"id": "a1", "type": "tags.tag", "fields": {"tag": "1a"}},
        {"id": "a2", "type": "tags.tag", "fields": {"tag": "2a"}},
        {"id": "a3", "type": "tags.tag", "fields": {"tag": "3a"}},
        {"id": "a4", "type": "tags.tag", "fields": {"tag": "4a"}},
        {"id": "fs", "type": "tags.tag", "fields": {"tag": "fs"}},
        {"id": "sx", "type": "tags.tag", "fields": {"tag": "fscx"}},
        {"id": "sy", "type": "tags.tag", "fields": {"tag": "fscy"}},
        {"id": "rz", "type": "tags.tag", "fields": {"tag": "frz"}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "src.position", "to": "p.point"}, {"from": "p.tags", "to": "o.before"},
        {"from": "src.origin", "to": "o.point"}, {"from": "o.tags", "to": "c1.before"},
        {"from": "src.primary", "to": "c1.colour"}, {"from": "c1.tags", "to": "c2.before"},
        {"from": "src.secondary", "to": "c2.colour"}, {"from": "c2.tags", "to": "c3.before"},
        {"from": "src.outline", "to": "c3.colour"}, {"from": "c3.tags", "to": "c4.before"},
        {"from": "src.back", "to": "c4.colour"}, {"from": "c4.tags", "to": "a1.before"},
        {"from": "src.primary_alpha", "to": "a1.alpha"}, {"from": "a1.tags", "to": "a2.before"},
        {"from": "src.secondary_alpha", "to": "a2.alpha"}, {"from": "a2.tags", "to": "a3.before"},
        {"from": "src.outline_alpha", "to": "a3.alpha"}, {"from": "a3.tags", "to": "a4.before"},
        {"from": "src.back_alpha", "to": "a4.alpha"}, {"from": "a4.tags", "to": "fs.before"},
        {"from": "src.size", "to": "fs.value"}, {"from": "fs.tags", "to": "sx.before"},
        {"from": "src.scale_x", "to": "sx.value"}, {"from": "sx.tags", "to": "sy.before"},
        {"from": "src.scale_y", "to": "sy.value"}, {"from": "sy.tags", "to": "rz.before"},
        {"from": "src.rotation", "to": "rz.value"}, {"from": "rz.tags", "to": "an.before"},
        {"from": "src.alignment", "to": "an.value"}, {"from": "an.tags", "to": "emit.tags"}]})";
    const NodeEffectRun r = runNodeEffect(doc, u8"g", u8"Default", graphOf(graph), opts);
    ASSERT_TRUE(r.ran);
    ASSERT_TRUE(r.problems.empty());
    ASSERT_EQ(r.lines.size(), 4u);
    const std::string l0 = narrow(r.lines[0].text);
    const std::string l1 = narrow(r.lines[1].text);
    const std::string l2 = narrow(r.lines[2].text);
    const std::string l3 = narrow(r.lines[3].text);
    EXPECT_EQ(l0, "{\\pos(120,240)\\org(150,250)\\1c&H010203&\\2c&H040506&\\3c&H070809&\\4c&H0A0B0C&\\1a&H20&\\2a&H50&\\3a&H50&\\4a&H50&\\fs55\\fscx120\\fscy80\\frz30\\an7}ki");
    EXPECT_TRUE(l1.contains("\\1c&HAA00BB&") && l1.contains("\\pos(120,240)")) << l1;
    EXPECT_TRUE(l2.contains("\\pos(50,60)\\org(50,60)")) << l2;
    EXPECT_TRUE(l3.contains("\\1c&H0000FF&\\2c&H00FF00&\\3c&HFF0000&\\4c&H112233&\\1a&H10&\\2a&H20&\\3a&H30&\\4a&H40&\\fs40\\fscx110\\fscy90\\frz15\\an2"))
        << l3;

    const std::string hasPosGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "src", "type": "units.source_tags"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "src.has_position", "to": "emit.when"}]})";
    const NodeEffectRun hp = runNodeEffect(doc, u8"g", u8"Default", graphOf(hasPosGraph), opts);
    ASSERT_TRUE(hp.ran);
    ASSERT_EQ(hp.lines.size(), 3u);
    EXPECT_EQ(narrow(hp.lines[0].text), "ki");
    EXPECT_EQ(narrow(hp.lines[1].text), "ra");
    EXPECT_EQ(narrow(hp.lines[2].text), "go");
}

TEST(NodeEffectsSourceTags, KeepTagsAndSourceTagsBlockTemplateExport)
{
    constexpr std::string_view kExpected =
        "Keeping the source Line's tags has no template form: the templater doesn't read them back.";
    const std::string keepGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"keep_tags": true}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}]})";
    const auto keepExp = exportTemplateLines(graphOf(keepGraph), u8"g");
    ASSERT_FALSE(keepExp.has_value());
    ASSERT_FALSE(keepExp.error().empty());
    EXPECT_EQ(keepExp.error().front().node, "syl");
    EXPECT_EQ(keepExp.error().front().message, kExpected);

    const std::string srcGraph = R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "src", "type": "units.source_tags"},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "src.position", "to": "pos.point"},
        {"from": "pos.tags", "to": "emit.tags"}]})";
    const auto srcExp = exportTemplateLines(graphOf(srcGraph), u8"g");
    ASSERT_FALSE(srcExp.has_value());
    ASSERT_FALSE(srcExp.error().empty());
    EXPECT_EQ(srcExp.error().front().node, "src");
    EXPECT_EQ(srcExp.error().front().message, kExpected);
}

TEST(NodeEffectExport, BuildExportsAndReportsHasBuild)
{
    const NodeGraph buildGraph = graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"}]})");
    for (const TemplateFormat format : {TemplateFormat::Stock, TemplateFormat::KaraOK}) {
        const auto lines = exportTemplateLines(buildGraph, u8"g", format);
        ASSERT_TRUE(lines.has_value());
        ASSERT_EQ(lines->size(), 3u);
        EXPECT_EQ((*lines)[0].effect, u8"code once");
        EXPECT_EQ((*lines)[0].text.find(u8'\n'), std::u8string::npos);
        EXPECT_EQ((*lines)[0].text.find(u8'\r'), std::u8string::npos);
        EXPECT_EQ((*lines)[1].effect, format == TemplateFormat::KaraOK ? u8"code line" : u8"code syl");
        EXPECT_TRUE((*lines)[2].effect.starts_with(
            format == TemplateFormat::KaraOK ? u8"template line notext fxgroup " : u8"template syl notext fxgroup "));
    }

    EditSession buildSession(fixtureWith(commentLine("graph g", graphText(buildGraph))));
    const auto buildRes = exportTemplateLines(buildSession, graphLineOf(buildSession.document(), u8"g"));
    ASSERT_TRUE(buildRes.has_value());
    EXPECT_EQ(buildRes->lines, 3);
    EXPECT_TRUE(buildRes->hasBuild);

    EditSession plainSession(presetDocument(kPresets[1]));
    const auto plainRes = exportTemplateLines(plainSession, graphLineOf(plainSession.document(), u8"bounce"));
    ASSERT_TRUE(plainRes.has_value());
    EXPECT_EQ(plainRes->lines, 4);
    EXPECT_FALSE(plainRes->hasBuild);
}

TEST(NodeEffectExport, MovePiecesLuaPathRespectsTrustAndOutsideBuildRefuses)
{
    const NodeGraph luaPath = graphOf(R"json({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path_expression": "u.x + t * 50, u.y"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]})json");
    const auto untrusted = exportTemplateLines(luaPath, u8"g", TemplateFormat::Stock, false);
    ASSERT_FALSE(untrusted.has_value());
    ASSERT_EQ(untrusted.error().size(), 1u);
    EXPECT_EQ(untrusted.error().front().node, "mv");
    EXPECT_EQ(untrusted.error().front().message, "runs only once you trust this Document's Lua");

    const auto trusted = exportTemplateLines(luaPath, u8"g", TemplateFormat::Stock, true);
    ASSERT_TRUE(trusted.has_value());
    EXPECT_EQ(trusted->size(), 3u);
    EXPECT_NE((*trusted)[0].text.find(u8"hk_compile_path"), std::u8string::npos);

    const NodeGraph outside = graphOf(R"json({"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "emit.units"},
        {"from": "mv.tags", "to": "emit.tags"}]})json");
    const auto outsideRes = exportTemplateLines(outside, u8"g", TemplateFormat::Stock, true);
    ASSERT_FALSE(outsideRes.has_value());
    ASSERT_EQ(outsideRes.error().size(), 1u);
    EXPECT_EQ(outsideRes.error().front().node, "mv");
    EXPECT_EQ(outsideRes.error().front().message, "moves pieces only inside a Build");
}

TEST(NodeEffectExport, BuildRefusesSourceTagsAndKeepTags)
{
    constexpr std::string_view kExpected =
        "Keeping the source Line's tags has no template form: the templater doesn't read them back.";
    const NodeGraph keepBuild = graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"keep_tags": true}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"}]})");
    const auto keepExp = exportTemplateLines(keepBuild, u8"g");
    ASSERT_FALSE(keepExp.has_value());
    ASSERT_FALSE(keepExp.error().empty());
    EXPECT_EQ(keepExp.error().front().node, "syl");
    EXPECT_EQ(keepExp.error().front().message, kExpected);

    const NodeGraph srcBuild = graphOf(R"({"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "src", "type": "units.source_tags"},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "1c"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "src.primary", "to": "c.colour"},
        {"from": "c.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]})");
    const auto srcExp = exportTemplateLines(srcBuild, u8"g");
    ASSERT_FALSE(srcExp.has_value());
    ASSERT_FALSE(srcExp.error().empty());
    EXPECT_EQ(srcExp.error().front().node, "src");
    EXPECT_EQ(srcExp.error().front().message, kExpected);
}
