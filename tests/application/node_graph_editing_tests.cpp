#include "hikari/application/edit_session.h"
#include "hikari/application/node_graph.h"
#include "hikari/application/node_graph_editing.h"
#include "hikari/core/ass_load.h"

#include <gtest/gtest.h>

#include <algorithm>
#include <cstring>
#include <optional>
#include <string>

using namespace hikari;
using namespace hikari::application;

namespace {

NodeGraph graphOf(std::string_view text)
{
    auto graph = parseGraph(text);
    EXPECT_TRUE(graph) << (graph ? "" : graph.error().node + " " + graph.error().message);
    return graph ? *graph : NodeGraph{};
}

NodeGraph palette()
{
    for (const NodeGraphPreset &p : nodeGraphPresets())
        if (p.templateFile == "10-palette.ass")
            return graphOf(p.graph);
    ADD_FAILURE() << "no palette preset";
    return {};
}

core::Document load(std::string_view text)
{
    std::vector<std::byte> bytes(text.size());
    std::memcpy(bytes.data(), text.data(), text.size());
    return core::loadAss(bytes).document;
}

constexpr std::string_view kFile = R"([Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Romaji,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,,{\k50}ka{\k50}ra
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx old,made
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx other,kept
)";

std::vector<std::u8string> effects(const core::Document &doc)
{
    std::vector<std::u8string> out;
    for (const core::LineRecord *line : doc.lines())
        out.push_back(line->effect);
    return out;
}

const DocumentGraph *graphNamed(const core::Document &doc, std::u8string_view name)
{
    static std::vector<DocumentGraph> graphs;
    graphs = documentGraphs(doc);
    for (const DocumentGraph &g : graphs)
        if (g.name == name)
            return &g;
    return nullptr;
}

}

TEST(NodeGraphEditing, TheCanvasRefusesWiresTheValidatorWouldRefuse)
{
    const NodeGraph graph = palette();
    const auto types = wireRefusal(graph, {{"palette", "value"}, {"place", "b"}});
    ASSERT_TRUE(types);
    EXPECT_EQ(types->reason, WireRefusal::Types);
    EXPECT_EQ(types->from, PortType::Colour);
    EXPECT_EQ(types->to, PortType::Number);
    EXPECT_EQ(wireRefusal(graph, {{"fill", "tags"}, {"fade", "before"}})->reason, WireRefusal::Loop);
    EXPECT_EQ(wireRefusal(graph, {{"k", "tags"}, {"k", "before"}})->reason, WireRefusal::SameNode);
    EXPECT_EQ(wireRefusal(graph, {{"k", "nothing"}, {"emit", "tags"}})->reason, WireRefusal::NotAnOutput);
    EXPECT_EQ(wireRefusal(graph, {{"k", "tags"}, {"emit", "nothing"}})->reason, WireRefusal::NotAnInput);
    EXPECT_EQ(wireRefusal(graph, {{"gone", "tags"}, {"emit", "tags"}})->reason, WireRefusal::UnknownNode);
}

TEST(NodeGraphEditing, AWireIntoAWiredInputReplacesItsWire)
{
    const NodeGraph graph = palette();
    const GraphWire wire{{"fade", "tags"}, {"emit", "tags"}};
    EXPECT_FALSE(wireRefusal(graph, wire));
    const NodeGraph wired = withWire(graph, wire);
    EXPECT_EQ(wired.wires.size(), graph.wires.size());
    EXPECT_TRUE(std::ranges::any_of(wired.wires, [](const GraphWire &w) {
        return w.from.node == "fade" && w.to.node == "emit" && w.to.port == "tags";
    }));
    EXPECT_FALSE(std::ranges::any_of(wired.wires, [](const GraphWire &w) { return w.from.node == "k" && w.to.node == "emit"; }));
}

TEST(NodeGraphEditing, RemovingOrRenamingANodeTakesItsWiresAlong)
{
    const NodeGraph graph = palette();
    const NodeGraph without = withoutNode(graph, "k");
    EXPECT_EQ(without.nodes.size(), graph.nodes.size() - 1);
    EXPECT_EQ(without.wires.size(), graph.wires.size() - 2);
    const auto renamed = withNodeRenamed(graph, "k", "karaoke_tag");
    ASSERT_TRUE(renamed);
    EXPECT_TRUE(validateGraph(*renamed).empty());
    EXPECT_FALSE(withNodeRenamed(graph, "k", "emit"));
    EXPECT_FALSE(withNodeRenamed(graph, "k", "has space"));
}

TEST(NodeGraphEditing, CalculateShowsOnlyTheInputsItsOperationReads)
{
    GraphNode calc{"calc", "math.calculate"};
    const auto fieldNames = [&] {
        std::vector<std::string> out;
        for (const FieldSpec *f : cardFields(calc))
            out.push_back(f->name);
        return out;
    };
    EXPECT_TRUE(readsInput(calc, "a") && readsInput(calc, "b"));
    EXPECT_FALSE(readsInput(calc, "c") || readsInput(calc, "p") || readsInput(calc, "ease"));
    EXPECT_EQ(fieldNames(), std::vector<std::string>{"op"});
    calc.fields["op"] = json::Json("map_range");
    EXPECT_TRUE(readsInput(calc, "e"));
    EXPECT_EQ(inputLabel(calc, "a"), "value");
    EXPECT_EQ(inputLabel(calc, "d"), "to low");
    calc.fields["op"] = json::Json("angle");
    EXPECT_TRUE(readsInput(calc, "p") && readsInput(calc, "q"));
    EXPECT_FALSE(readsInput(calc, "a"));
    calc.fields["op"] = json::Json("ease");
    EXPECT_EQ(inputLabel(calc, "a"), "t");
    EXPECT_EQ(fieldNames(), (std::vector<std::string>{"op", "ease"}));
    const GraphNode fade{"f", "tags.fade"};
    EXPECT_TRUE(readsInput(fade, "in"));
    EXPECT_EQ(inputLabel(fade, "in"), "in");
    GraphNode tag{"t", "tags.tag"};
    EXPECT_TRUE(readsInput(tag, "value"));
    EXPECT_FALSE(readsInput(tag, "point"));
    tag.fields["tag"] = json::Json("pos");
    EXPECT_TRUE(readsInput(tag, "point"));
    EXPECT_FALSE(readsInput(tag, "value"));
    EXPECT_EQ(inputLabel(tag, "point"), "point");
    tag.fields["tag"] = json::Json("clip");
    EXPECT_TRUE(readsInput(tag, "point") && readsInput(tag, "point2") && readsInput(tag, "drawing"));
    tag.fields["tag"] = json::Json("fade");
    EXPECT_TRUE(readsInput(tag, "fade"));
    EXPECT_FALSE(readsInput(tag, "value"));

    PluginNode plugin{"example.cond", "Example", "Conditional", "", {}};
    plugin.spec.id = pluginNodeType("example.cond", "cond");
    plugin.spec.category = "example.cond";
    FieldSpec flag{"relative", FieldKind::Bool, json::Json(false), "Relative."};
    FieldSpec angle{"rotation", FieldKind::Number, json::Json(0), "Angle."};
    angle.shownWhen = FieldCondition{"relative", {json::Json(true)}};
    plugin.spec.fields = {flag, angle};
    setPluginNodes({plugin}, {});
    GraphNode cond{"c", plugin.spec.id};
    EXPECT_FALSE(readsInput(cond, "rotation"));
    EXPECT_EQ(cardFields(cond).size(), 1u);
    cond.fields["relative"] = json::Json(true);
    EXPECT_TRUE(readsInput(cond, "rotation"));
    EXPECT_EQ(cardFields(cond).size(), 2u);
    setPluginNodes({}, {});
}

TEST(NodeGraphEditing, ANodePutOnAWireTakesItsPlace)
{
    NodeGraph graph = palette();
    graph.nodes.push_back({"calc", "math.calculate"});
    const GraphWire wire{{"place", "result"}, {"palette", "index"}};
    const auto put = withNodeOnWire(graph, "calc", wire);
    ASSERT_TRUE(put);
    EXPECT_EQ(put->wires.size(), graph.wires.size() + 1);
    const auto has = [&](std::string_view from, std::string_view fromPort, std::string_view to, std::string_view toPort) {
        return std::ranges::any_of(put->wires, [&](const GraphWire &w) {
            return w.from.node == from && w.from.port == fromPort && w.to.node == to && w.to.port == toPort;
        });
    };
    EXPECT_TRUE(has("place", "result", "calc", "a"));
    EXPECT_TRUE(has("calc", "result", "palette", "index"));
    EXPECT_FALSE(has("place", "result", "palette", "index"));
    EXPECT_TRUE(validateGraph(*put).empty());
}

TEST(NodeGraphEditing, ANodeGoesOnAWireOnlyWhereItFits)
{
    NodeGraph graph = palette();
    graph.nodes.push_back({"fade2", "tags.fade"});
    EXPECT_FALSE(withNodeOnWire(graph, "fade2", {{"place", "result"}, {"palette", "index"}}));
    EXPECT_FALSE(withNodeOnWire(graph, "k", {{"fade", "tags"}, {"fill", "before"}}));
    EXPECT_FALSE(withNodeOnWire(graph, "place", {{"place", "result"}, {"palette", "index"}}));
    EXPECT_FALSE(withNodeOnWire(graph, "fade2", {{"fade", "tags"}, {"emit", "tags"}}));
    const auto put = withNodeOnWire(graph, "fade2", {{"fade", "tags"}, {"fill", "before"}});
    ASSERT_TRUE(put);
    EXPECT_TRUE(validateGraph(*put).empty());
}

TEST(NodeGraphEditing, DisconnectingANodeKeepsItAndTheOtherWires)
{
    const NodeGraph graph = palette();
    const NodeGraph loose = withNodeDisconnected(graph, "fill");
    EXPECT_EQ(loose.nodes.size(), graph.nodes.size());
    EXPECT_EQ(loose.wires.size(), graph.wires.size() - 3);
}

TEST(NodeGraphEditing, CopyKeepsTheChosenNodesAndTheWiresBetweenThem)
{
    const NodeGraph graph = palette();
    ASSERT_FALSE(graph.wires.empty());
    const GraphWire &first = graph.wires.front();
    const std::vector<std::string> two{first.from.node, first.to.node};
    const auto between = std::ranges::count_if(graph.wires, [&](const GraphWire &w) {
        return std::ranges::find(two, w.from.node) != two.end() && std::ranges::find(two, w.to.node) != two.end();
    });
    const NodeGraph clip = copiedNodes(graph, two);
    ASSERT_EQ(clip.nodes.size(), 2u);
    EXPECT_EQ(std::ssize(clip.wires), between);
    EXPECT_TRUE(std::ranges::all_of(clip.nodes, [](const GraphNode &n) { return n.at.has_value(); }));
    EXPECT_EQ(clip.target, graph.target);
}

TEST(NodeGraphEditing, PasteLandsAtThePointAndRenamesTakenIds)
{
    const NodeGraph graph = palette();
    const GraphWire &first = graph.wires.front();
    const std::vector<std::string> two{first.from.node, first.to.node};
    const NodeGraph clip = copiedNodes(graph, two);

    const PastedNodes once = withPasted(graph, clip, {1000, 2000});
    EXPECT_EQ(once.graph.nodes.size(), graph.nodes.size() + 2);
    EXPECT_EQ(once.graph.wires.size(), graph.wires.size() + clip.wires.size());
    EXPECT_EQ(once.ids, (std::vector<std::string>{clip.nodes[0].id + "_2", clip.nodes[1].id + "_2"}));
    double left = 1e9, top = 1e9;
    for (const GraphNode &n : once.graph.nodes)
        if (std::ranges::find(once.ids, n.id) != once.ids.end()) {
            left = std::min(left, n.at->first);
            top = std::min(top, n.at->second);
        }
    EXPECT_EQ(left, 1000);
    EXPECT_EQ(top, 2000);
    EXPECT_TRUE(validateGraph(once.graph).empty());

    const PastedNodes twice = withPasted(once.graph, copiedNodes(once.graph, once.ids), {0, 0});
    EXPECT_EQ(twice.ids, (std::vector<std::string>{clip.nodes[0].id + "_3", clip.nodes[1].id + "_3"}));

    const PastedNodes fresh = withPasted(NodeGraph{}, clip, {0, 0});
    EXPECT_EQ(fresh.ids, (std::vector<std::string>{clip.nodes[0].id, clip.nodes[1].id}));
    EXPECT_EQ(fresh.graph.wires.size(), clip.wires.size());
}

TEST(NodeGraphEditing, MovingSeveralNodesLeavesTheOthers)
{
    const NodeGraph graph = laidOutGraph(palette());
    ASSERT_GE(graph.nodes.size(), 3u);
    const std::vector<std::string> two{graph.nodes[0].id, graph.nodes[1].id};
    const NodeGraph moved = withNodesMoved(graph, two, 20, -40);
    EXPECT_EQ(moved.nodes[0].at, std::pair(graph.nodes[0].at->first + 20, graph.nodes[0].at->second - 40));
    EXPECT_EQ(moved.nodes[1].at, std::pair(graph.nodes[1].at->first + 20, graph.nodes[1].at->second - 40));
    EXPECT_EQ(moved.nodes[2].at, graph.nodes[2].at);
}

TEST(NodeGraphEditing, BypassAndCollapseAreSetOnTheChosenNodesOnly)
{
    NodeGraph graph;
    graph.nodes.push_back({"fade", "tags.fade"});
    graph.nodes.push_back({"fade2", "tags.fade"});
    graph.nodes.push_back({"fade3", "tags.fade"});
    const std::vector<std::string> two{"fade", "fade3"};
    const NodeGraph bypassed = withNodesBypassed(graph, two, true);
    EXPECT_TRUE(bypassed.nodes[0].bypass);
    EXPECT_FALSE(bypassed.nodes[1].bypass);
    EXPECT_TRUE(bypassed.nodes[2].bypass);
    EXPECT_FALSE(bypassed.nodes[0].collapsed);
    EXPECT_FALSE(withNodesBypassed(bypassed, two, false).nodes[2].bypass);

    const NodeGraph collapsed = withNodesCollapsed(graph, std::vector<std::string>{"fade2"}, true);
    EXPECT_FALSE(collapsed.nodes[0].collapsed);
    EXPECT_TRUE(collapsed.nodes[1].collapsed);
    EXPECT_FALSE(collapsed.nodes[1].bypass);
    EXPECT_FALSE(withNodesCollapsed(collapsed, std::vector<std::string>{"fade2"}, false).nodes[1].collapsed);
}

TEST(NodeGraphEditing, ShowingAnInputAddsItOnceAndHidingItTakesItOff)
{
    NodeGraph graph;
    graph.nodes.push_back({"pop", "tags.fade"});
    graph.nodes.push_back({"pop2", "tags.fade"});
    const NodeGraph shown = withInputShown(withInputShown(graph, "pop", "in", true), "pop", "out", true);
    EXPECT_EQ(shown.nodes[0].shown, (std::vector<std::string>{"in", "out"}));
    EXPECT_TRUE(shown.nodes[1].shown.empty());
    EXPECT_EQ(withInputShown(shown, "pop", "in", true).nodes[0].shown, (std::vector<std::string>{"out", "in"}));
    EXPECT_EQ(withInputShown(shown, "pop", "in", false).nodes[0].shown, (std::vector<std::string>{"out"}));
    EXPECT_EQ(withInputShown(graph, "pop", "in", false).nodes[0].shown, std::vector<std::string>{});
}

namespace {

std::optional<std::pair<double, double>> at(const NodeGraph &graph, std::string_view id)
{
    const auto it = std::ranges::find(graph.nodes, id, &GraphNode::id);
    return it == graph.nodes.end() ? std::nullopt : it->at;
}

NodeGraph twoNodesAndAWire()
{
    return graphOf(R"({"format": 1, "nodes": [
        {"id": "n", "type": "values.number", "at": [100, 100]},
        {"id": "sum", "type": "math.calculate", "at": [400, 100]},
        {"id": "far", "type": "values.number", "at": [900, 600]}],
        "wires": [{"from": "n.value", "to": "sum.a", "via": [[250, 150]]}]})");
}

}

TEST(NodeGraphEditing, AFrameHoldsTheNodesWhosePositionFallsInIt)
{
    NodeGraph graph = withFrame(twoNodesAndAWire(), GraphFrame{"Intro", {80, 60}, {500, 200}});
    EXPECT_EQ(nodesInFrame(graph, 0), (std::vector<std::string>{"n", "sum"}));
    EXPECT_TRUE(nodesInFrame(graph, 1).empty());

    const NodeGraph moved = withFrameMoved(graph, 0, 40, -20);
    EXPECT_EQ(moved.frames[0].at, std::pair(120.0, 40.0));
    EXPECT_EQ(at(moved, "n"), std::pair(140.0, 80.0));
    EXPECT_EQ(at(moved, "sum"), std::pair(440.0, 80.0));
    EXPECT_EQ(at(moved, "far"), std::pair(900.0, 600.0));
    EXPECT_EQ(moved.wires[0].via, (std::vector<std::pair<double, double>>{{290, 130}}));

    const NodeGraph reshaped = withFrameReshaped(graph, 0, {80, 60}, {200, 200});
    EXPECT_EQ(nodesInFrame(reshaped, 0), std::vector<std::string>{"n"});
    EXPECT_EQ(withFrameRenamed(graph, 0, "Outro").frames[0].title, "Outro");

    const NodeGraph gone = withoutFrame(graph, 0);
    EXPECT_TRUE(gone.frames.empty());
    EXPECT_EQ(gone.nodes.size(), 3u);
    EXPECT_EQ(graphText(withoutFrame(graph, 3)), graphText(graph));
}

TEST(NodeGraphEditing, ReroutePointsSitOnTheWireIntoAnInputInOrder)
{
    const GraphEnd into{"sum", "a"};
    const NodeGraph first = withReroute(twoNodesAndAWire(), into, 0, {180, 120});
    EXPECT_EQ(first.wires[0].via, (std::vector<std::pair<double, double>>{{180, 120}, {250, 150}}));
    const NodeGraph last = withReroute(first, into, 9, {320, 140});
    EXPECT_EQ(last.wires[0].via.back(), std::pair(320.0, 140.0));
    EXPECT_EQ(withRerouteMoved(last, into, 1, {260, 160}).wires[0].via[1], std::pair(260.0, 160.0));
    EXPECT_EQ(withoutReroute(last, into, 0).wires[0].via,
              (std::vector<std::pair<double, double>>{{250, 150}, {320, 140}}));
    EXPECT_EQ(graphText(withReroute(last, GraphEnd{"sum", "b"}, 0, {0, 0})), graphText(last));
}

TEST(NodeGraphEditing, MovingBothEndsOfAWireMovesItsReroutePoints)
{
    const NodeGraph graph = twoNodesAndAWire();
    const std::vector<std::string> both{"n", "sum"}, one{"n"};
    EXPECT_EQ(withNodesMoved(graph, both, 10, 20).wires[0].via[0], std::pair(260.0, 170.0));
    EXPECT_EQ(withNodesMoved(graph, one, 10, 20).wires[0].via[0], std::pair(250.0, 150.0));
}

TEST(NodeGraphEditing, CopyTakesTheFramesOfTheCopiedNodesAndPasteMovesThemWithTheReroutes)
{
    NodeGraph graph = withFrame(twoNodesAndAWire(), GraphFrame{"Intro", {80, 60}, {500, 200}});
    graph = withFrame(std::move(graph), GraphFrame{"Far", {880, 580}, {300, 200}});
    const std::vector<std::string> both{"n", "sum"};
    const NodeGraph clip = copiedNodes(graph, both);
    ASSERT_EQ(clip.frames.size(), 1u);
    EXPECT_EQ(clip.frames[0].title, "Intro");

    const PastedNodes pasted = withPasted(graph, clip, {1100, 100});
    ASSERT_EQ(pasted.graph.frames.size(), 3u);
    EXPECT_EQ(pasted.graph.frames[2].at, std::pair(1080.0, 60.0));
    EXPECT_EQ(pasted.graph.wires.back().via, (std::vector<std::pair<double, double>>{{1250, 150}}));
}

TEST(NodeGraphEditing, AFieldIsSetOnSeveralNodesOrTakenOffThem)
{
    NodeGraph graph;
    graph.nodes.push_back({"fade", "tags.fade"});
    graph.nodes.push_back({"fade2", "tags.fade"});
    graph.nodes.push_back({"fade3", "tags.fade"});
    const std::vector<std::string> two{"fade", "fade3"};
    const NodeGraph set = withFieldOnNodes(graph, two, "fade_in", json::Json(150));
    EXPECT_EQ(nodeField(set.nodes[0], "fade_in").asNumber(), 150);
    EXPECT_EQ(set.nodes[1].fields.find("fade_in"), nullptr);
    EXPECT_EQ(nodeField(set.nodes[2], "fade_in").asNumber(), 150);
    const NodeGraph reset = withFieldOnNodes(set, two, "fade_in", std::nullopt);
    EXPECT_EQ(reset.nodes[0].fields.find("fade_in"), nullptr);
    EXPECT_EQ(reset.nodes[2].fields.find("fade_in"), nullptr);
}

TEST(NodeGraphEditing, NewNodesGetAFreeIdFromTheirType)
{
    NodeGraph graph;
    EXPECT_EQ(freeNodeId(graph, "math.random"), "random");
    graph.nodes.push_back({"random", "math.random"});
    graph.nodes.push_back({"random2", "math.random"});
    EXPECT_EQ(freeNodeId(graph, "math.random"), "random3");
}

TEST(NodeGraphEditing, EveryPresetIsValidAndLaysOutLeftToRight)
{
    ASSERT_EQ(nodeGraphPresets().size(), 18u);
    for (const NodeGraphPreset &p : nodeGraphPresets()) {
        const NodeGraph graph = laidOutGraph(graphOf(p.graph));
        EXPECT_TRUE(validateGraph(graph).empty()) << p.templateFile;
        std::map<std::string, std::pair<double, double>> at;
        for (const GraphNode &n : graph.nodes) {
            ASSERT_TRUE(n.at) << p.templateFile << " " << n.id;
            at[n.id] = *n.at;
        }
        for (const GraphWire &w : graph.wires)
            EXPECT_LT(at[w.from.node].first, at[w.to.node].first) << p.templateFile << " " << w.from.node << " " << w.to.node;
    }
}

TEST(NodeGraphEditing, LayoutKeepsThePositionsTheUserGave)
{
    NodeGraph graph = palette();
    graph.nodes.front().at = std::pair(900.0, 700.0);
    EXPECT_EQ(laidOutGraph(graph).nodes.front().at, std::pair(900.0, 700.0));
}

TEST(NodeGraphEditing, LayoutLeavesNoRoomForFoldedOutputs)
{
    NodeGraph graph;
    graph.nodes.push_back({"info", "units.info"});
    graph.nodes.push_back({"place", "values.number"});
    ASSERT_TRUE(foldsUnwiredOutputs(graph.nodes.front()));
    EXPECT_TRUE(foldsUnwiredOutputs(GraphNode{"src", "units.source_tags"}));
    const NodeGraph laid = laidOutGraph(graph);
    EXPECT_LT(laid.nodes.back().at->second - laid.nodes.front().at->second, 150.0);
}

TEST(NodeGraphEditing, GraphLinesChangeOneUndoStepAtATime)
{
    EditSession session(load(kFile));
    EXPECT_EQ(freeGraphName(session.document(), u8"Colour per line"), u8"Colour per line");
    const auto added = addGraph(session, u8"old", u8"Romaji", palette());
    ASSERT_TRUE(added);
    EXPECT_EQ(session.history().back().name, "New graph");
    EXPECT_EQ(freeGraphName(session.document(), u8"old"), u8"old 2");
    EXPECT_FALSE(addGraph(session, u8"old", u8"Romaji", palette()));
    EXPECT_FALSE(addGraph(session, u8"my karaoke", u8"Romaji", palette()));
    EXPECT_EQ(effects(session.document()).front(), u8"graph old") << "a first graph goes before every Line";

    NodeGraph seeded = palette();
    seeded.seed = 7;
    ASSERT_TRUE(editGraph(session, *added, seeded));
    EXPECT_EQ(session.history().back().name, "Edit graph");
    EXPECT_EQ(graphNamed(session.document(), u8"old")->graph->seed, 7);

    ASSERT_TRUE(setGraphStyle(session, *added, u8"Other"));
    EXPECT_EQ(graphNamed(session.document(), u8"old")->style, u8"Other");

    ASSERT_TRUE(renameGraph(session, *added, u8"new"));
    EXPECT_EQ(session.history().back().name, "Rename graph");
    EXPECT_EQ(effects(session.document()),
              (std::vector<std::u8string>{u8"graph new", u8"", u8"fx new", u8"fx other"}));

    const std::size_t steps = session.historySize();
    ASSERT_TRUE(deleteGraph(session, *added));
    EXPECT_EQ(session.historySize(), steps + 1);
    EXPECT_EQ(effects(session.document()), (std::vector<std::u8string>{u8"", u8"fx other"}));
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(effects(session.document()).size(), 4u);
}

TEST(NodeGraphEditing, AGroupsGraphIsEditedInPlace)
{
    const std::vector<std::string> chosen{"place", "palette"};
    const auto grouped = groupedNodes(palette(), chosen, "colour");
    ASSERT_TRUE(grouped);
    EXPECT_FALSE(groupedNodes(palette(), chosen, "emit")) << "the id is taken";
    const std::vector<std::string> path{"colour"};
    auto inner = graphAt(*grouped, path);
    ASSERT_TRUE(inner);
    EXPECT_EQ(inner->nodes.size(), 4u) << "the two nodes, the Group input and the Group output";
    for (GraphNode &n : inner->nodes)
        if (n.id == "place")
            n.fields["b"] = json::Json(2);
    const auto edited = withGraphAt(*grouped, path, *inner);
    ASSERT_TRUE(edited);
    EXPECT_TRUE(validateGraph(*edited).empty());
    EXPECT_EQ(nodeField(graphAt(*edited, path)->nodes.front(), "b").asNumber(), 2);
    const std::vector<std::string> nowhere{"emit"};
    EXPECT_FALSE(graphAt(*grouped, nowhere));
}

TEST(NodeGraphEditing, ASnippetGoesInAsOneGroupAtThePointer)
{
    const NodeGraph snippet = palette();
    const auto added = withSnippet(palette(), snippet, "Romaji_fade", {300, 120});
    ASSERT_TRUE(added);
    EXPECT_FALSE(withSnippet(palette(), snippet, "emit", {0, 0})) << "the id is taken";
    EXPECT_FALSE(withSnippet(palette(), NodeGraph{}, "empty", {0, 0}));
    ASSERT_EQ(added->nodes.size(), palette().nodes.size() + 1);
    const GraphNode &group = added->nodes.back();
    EXPECT_EQ(group.type, "groups.group");
    EXPECT_EQ(group.at, std::pair(300.0, 120.0));
    EXPECT_EQ(added->wires.size(), palette().wires.size());
    const std::vector<std::string> path{"Romaji_fade"};
    const auto inner = graphAt(*added, path);
    ASSERT_TRUE(inner);
    EXPECT_EQ(inner->nodes.size(), snippet.nodes.size() + 2) << "the snippet's nodes, the Group input and the Group output";
    EXPECT_EQ(inner->wires.size(), snippet.wires.size());
    EXPECT_TRUE(validateGraph(*added).empty());
}

TEST(NodeGraphEditing, BuildTwoStageWiringAllowsPieceTimesIntoTagsAndRefusesLoops)
{
    NodeGraph g;
    g.nodes = {{"syl", "units.for_each"},
               {"frames", "units.frames"},
               {"tr", "tags.transform"},
               {"rep", "units.repeat"},
               {"tag", "tags.tag"},
               {"build", "output.build"}};
    g.wires = {{{"syl", "units"}, {"frames", "units"}}, {{"frames", "units"}, {"build", "units"}}};

    const GraphWire toTr{{"build", "piece_start"}, {"tr", "t1"}};
    const GraphWire fromTr{{"tr", "tags"}, {"build", "tags"}};
    EXPECT_EQ(wireRefusal(g, toTr), std::nullopt);
    const NodeGraph g1 = withWire(g, toTr);
    EXPECT_EQ(wireRefusal(g1, fromTr), std::nullopt);
    const NodeGraph g2 = withWire(g, fromTr);
    EXPECT_EQ(wireRefusal(g2, toTr), std::nullopt);

    const auto backIntoUnits = wireRefusal(g, {{"build", "piece_start"}, {"frames", "start"}});
    ASSERT_TRUE(backIntoUnits);
    EXPECT_EQ(backIntoUnits->reason, WireRefusal::Loop);

    NodeGraph g3 = withWire(withWire(g, {{"build", "units"}, {"rep", "units"}}), {{"rep", "j"}, {"tag", "value"}});
    const auto unitsToTags = wireRefusal(g3, {{"tag", "tags"}, {"build", "tags"}});
    ASSERT_TRUE(unitsToTags);
    EXPECT_EQ(unitsToTags->reason, WireRefusal::Loop);
}
