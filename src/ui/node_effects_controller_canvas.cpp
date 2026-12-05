#include "node_catalogue_text.h"
#include "node_effects_controller.h"

#include "hikari/application/guide_links.h"
#include "hikari/application/node_catalogue.h"
#include "hikari/application/node_graph.h"
#include "hikari/application/node_graph_editing.h"

#include <QClipboard>
#include <QGuiApplication>
#include <QUrl>

#include <algorithm>
#include <optional>
#include <string>
#include <vector>

namespace hikari::ui {

using application::GraphFrame;
using application::GraphNode;
using application::GraphWire;
using application::NodeGraph;

namespace {

QClipboard *clipboard()
{
    return qobject_cast<QGuiApplication *>(QCoreApplication::instance()) ? QGuiApplication::clipboard() : nullptr;
}

std::vector<std::string> idsOf(const QStringList &nodes)
{
    std::vector<std::string> ids;
    for (const QString &n : nodes)
        ids.push_back(n.toStdString());
    return ids;
}

std::optional<NodeGraph> clipboardGraph()
{
    const QClipboard *c = clipboard();
    if (!c)
        return std::nullopt;
    auto clip = application::parseGraph(c->text().toStdString());
    if (!clip || clip->nodes.empty())
        return std::nullopt;
    return std::move(*clip);
}

GraphWire wireOf(const QString &fromNode, const QString &fromPort, const QString &toNode, const QString &toPort)
{
    return {{fromNode.toStdString(), fromPort.toStdString()}, {toNode.toStdString(), toPort.toStdString()}};
}

}

QString NodeEffectsController::insertNodeOnWire(const QString &type, double x, double y, const QString &fromNode,
                                                const QString &fromPort, const QString &toNode, const QString &toPort)
{
    std::optional<NodeGraph> v = view();
    if (!v || !application::nodeSpec(type.toStdString()))
        return {};
    const std::string id = application::freeNodeId(*v, type.toStdString());
    GraphNode node{id, type.toStdString()};
    node.at = std::pair(x, y);
    v->nodes.push_back(std::move(node));
    const auto put = application::withNodeOnWire(std::move(*v), id, wireOf(fromNode, fromPort, toNode, toPort));
    if (!put)
        return {};
    editView(*put);
    addRecent(type);
    setSelection({QString::fromStdString(id)});
    return QString::fromStdString(id);
}

bool NodeEffectsController::putNodeOnWire(const QString &node, const QString &fromNode, const QString &fromPort,
                                          const QString &toNode, const QString &toPort)
{
    std::optional<NodeGraph> v = view();
    const auto put = v ? application::withNodeOnWire(std::move(*v), node.toStdString(),
                                                     wireOf(fromNode, fromPort, toNode, toPort))
                       : std::nullopt;
    if (!put)
        return false;
    editView(*put);
    return true;
}

bool NodeEffectsController::fitsOnWire(const QString &node, const QString &fromNode, const QString &fromPort,
                                       const QString &toNode, const QString &toPort) const
{
    const std::optional<NodeGraph> v = view();
    return v && application::withNodeOnWire(*v, node.toStdString(), wireOf(fromNode, fromPort, toNode, toPort));
}

void NodeEffectsController::disconnectAll(const QString &node)
{
    std::optional<NodeGraph> v = view();
    if (!v)
        return;
    const NodeGraph loose = application::withNodeDisconnected(*v, node.toStdString());
    if (loose.wires.size() != v->wires.size())
        editView(loose);
}

QVariantList NodeEffectsController::connectChoices(const QString &node, const QString &port, bool input) const
{
    QVariantList out;
    const std::optional<NodeGraph> v = view();
    if (!v)
        return out;
    for (const GraphNode &n : v->nodes) {
        const auto ports = application::nodePorts(n);
        if (!ports || n.id == node.toStdString())
            continue;
        for (const application::PortSpec &p : input ? ports->outputs : ports->inputs) {
            const QString other = QString::fromStdString(n.id), name = QString::fromStdString(p.name);
            const GraphWire wire = input ? wireOf(other, name, node, port) : wireOf(node, port, other, name);
            if (application::wireRefusal(*v, wire))
                continue;
            out << QVariantMap{{QStringLiteral("node"), other},
                               {QStringLiteral("port"), name},
                               {QStringLiteral("title"), nodeTitle(n.type)},
                               {QStringLiteral("type"), QString::fromUtf8(application::portTypeName(p.type))}};
        }
    }
    return out;
}

void NodeEffectsController::resetField(const QString &node, const QString &field)
{
    std::optional<NodeGraph> v = view();
    if (!v)
        return;
    const auto it = std::ranges::find(v->nodes, node.toStdString(), &GraphNode::id);
    if (it == v->nodes.end() || !it->fields.find(field.toStdString()))
        return;
    const std::vector<std::string> one{it->id};
    editView(application::withFieldOnNodes(std::move(*v), one, field.toStdString(), std::nullopt));
}

QString NodeEffectsController::nodeGuideUrl(const QString &type) const
{
    QString anchor = type;
    anchor.replace(QLatin1Char('.'), QLatin1Char('-'));
    return QString::fromStdString(application::guideUrl(application::GuideSurface::Panel, "NodeGraph")) +
           QStringLiteral("#node-") + anchor;
}

bool NodeEffectsController::openNodeGuide(const QString &type) const
{
    return m_openUrl && m_openUrl(QUrl(nodeGuideUrl(type)));
}

bool NodeEffectsController::openTrustGuide() const
{
    return m_openUrl && m_openUrl(QUrl(QString::fromStdString(application::guideUrl(application::GuideSurface::Panel, "NodeGraph")) +
                                       QStringLiteral("#lua-trust")));
}

QStringList NodeEffectsController::luaNodes() const
{
    QStringList ids;
    if (!m_graph)
        return ids;
    if (const auto flat = application::flattenGraph(*m_graph))
        for (const GraphNode &n : flat->nodes)
            if (application::isLuaNode(n))
                ids.append(QString::fromStdString(n.id));
    return ids;
}

void NodeEffectsController::disconnectOutput(const QString &node, const QString &port)
{
    std::optional<NodeGraph> v = view();
    if (!v)
        return;
    const std::size_t before = v->wires.size();
    std::erase_if(v->wires, [&](const GraphWire &w) {
        return w.from.node == node.toStdString() && w.from.port == port.toStdString();
    });
    if (v->wires.size() != before)
        editView(*v);
}

void NodeEffectsController::watchClipboard()
{
    if (QClipboard *c = clipboard())
        connect(c, &QClipboard::dataChanged, this, &NodeEffectsController::clipboardChanged);
}

bool NodeEffectsController::canPaste() const
{
    return clipboardGraph().has_value();
}

bool NodeEffectsController::copySelection()
{
    const std::optional<NodeGraph> v = view();
    QClipboard *c = clipboard();
    if (!v || !c || m_selection.isEmpty())
        return false;
    c->setText(QString::fromStdString(application::graphText(application::copiedNodes(*v, idsOf(m_selection)))));
    return true;
}

bool NodeEffectsController::cutSelection()
{
    if (!copySelection())
        return false;
    removeSelected();
    return true;
}

QStringList NodeEffectsController::placed(NodeGraph view, const NodeGraph &clip, double x, double y)
{
    application::PastedNodes pasted = application::withPasted(std::move(view), clip, {x, y});
    editView(pasted.graph);
    QStringList ids;
    for (const std::string &id : pasted.ids)
        ids << QString::fromStdString(id);
    setSelection(ids);
    return ids;
}

QStringList NodeEffectsController::paste(double x, double y)
{
    std::optional<NodeGraph> v = view();
    const std::optional<NodeGraph> clip = clipboardGraph();
    if (!v || !clip)
        return {};
    return placed(std::move(*v), *clip, x, y);
}

QStringList NodeEffectsController::duplicateSelection()
{
    std::optional<NodeGraph> v = view();
    if (!v || m_selection.isEmpty())
        return {};
    const NodeGraph clip = application::copiedNodes(*v, idsOf(m_selection));
    if (clip.nodes.empty())
        return {};
    const auto left = std::ranges::min(clip.nodes, {}, [](const GraphNode &n) { return n.at->first; }).at->first;
    const auto top = std::ranges::min(clip.nodes, {}, [](const GraphNode &n) { return n.at->second; }).at->second;
    return placed(std::move(*v), clip, left + 20, top + 20);
}

void NodeEffectsController::moveNodes(const QStringList &nodes, double dx, double dy)
{
    std::optional<NodeGraph> v = view();
    if (!v || nodes.isEmpty() || (dx == 0 && dy == 0))
        return;
    editView(application::withNodesMoved(std::move(*v), idsOf(nodes), dx, dy));
}

void NodeEffectsController::editViewIfChanged(const NodeGraph &from, const NodeGraph &to)
{
    if (application::graphText(to) != application::graphText(from))
        editView(to);
}

void NodeEffectsController::setBypassed(const QStringList &nodes, bool bypass)
{
    if (const std::optional<NodeGraph> v = view(); v && !nodes.isEmpty())
        editViewIfChanged(*v, application::withNodesBypassed(*v, idsOf(nodes), bypass));
}

void NodeEffectsController::setShown(const QString &node, const QString &input, bool shown)
{
    if (const std::optional<NodeGraph> v = view())
        editViewIfChanged(*v, application::withInputShown(*v, node.toStdString(), input.toStdString(), shown));
}

void NodeEffectsController::setCollapsed(const QStringList &nodes, bool collapsed)
{
    if (const std::optional<NodeGraph> v = view(); v && !nodes.isEmpty())
        editViewIfChanged(*v, application::withNodesCollapsed(*v, idsOf(nodes), collapsed));
}

QVariantList NodeEffectsController::frames() const
{
    QVariantList out;
    const std::optional<NodeGraph> v = view();
    if (!v)
        return out;
    for (const GraphFrame &f : v->frames)
        out << QVariantMap{{QStringLiteral("title"), QString::fromStdString(f.title)},
                           {QStringLiteral("x"), f.at.first},
                           {QStringLiteral("y"), f.at.second},
                           {QStringLiteral("width"), f.size.first},
                           {QStringLiteral("height"), f.size.second}};
    return out;
}

void NodeEffectsController::addFrame(double x, double y, double width, double height, const QString &title)
{
    if (const std::optional<NodeGraph> v = view(); v && width > 0 && height > 0)
        editView(application::withFrame(*v, GraphFrame{title.toStdString(), {x, y}, {width, height}}));
}

void NodeEffectsController::moveFrame(int frame, double dx, double dy)
{
    if (const std::optional<NodeGraph> v = view(); v && frame >= 0 && (dx != 0 || dy != 0))
        editViewIfChanged(*v, application::withFrameMoved(*v, std::size_t(frame), dx, dy));
}

void NodeEffectsController::reshapeFrame(int frame, double x, double y, double width, double height)
{
    if (const std::optional<NodeGraph> v = view(); v && frame >= 0 && width > 0 && height > 0)
        editViewIfChanged(*v, application::withFrameReshaped(*v, std::size_t(frame), {x, y}, {width, height}));
}

void NodeEffectsController::renameFrame(int frame, const QString &title)
{
    if (const std::optional<NodeGraph> v = view(); v && frame >= 0)
        editViewIfChanged(*v, application::withFrameRenamed(*v, std::size_t(frame), title.trimmed().toStdString()));
}

void NodeEffectsController::deleteFrame(int frame)
{
    if (const std::optional<NodeGraph> v = view(); v && frame >= 0)
        editViewIfChanged(*v, application::withoutFrame(*v, std::size_t(frame)));
}

QStringList NodeEffectsController::nodesInFrame(int frame) const
{
    QStringList out;
    if (const std::optional<NodeGraph> v = view(); v && frame >= 0)
        for (const std::string &id : application::nodesInFrame(application::laidOutGraph(*v), std::size_t(frame)))
            out << QString::fromStdString(id);
    return out;
}

void NodeEffectsController::addReroute(const QString &toNode, const QString &toPort, int index, double x, double y)
{
    if (const std::optional<NodeGraph> v = view(); v && index >= 0)
        editViewIfChanged(*v, application::withReroute(*v, {toNode.toStdString(), toPort.toStdString()}, std::size_t(index), {x, y}));
}

void NodeEffectsController::moveReroute(const QString &toNode, const QString &toPort, int index, double x, double y)
{
    if (const std::optional<NodeGraph> v = view(); v && index >= 0)
        editViewIfChanged(*v, application::withRerouteMoved(*v, {toNode.toStdString(), toPort.toStdString()}, std::size_t(index), {x, y}));
}

void NodeEffectsController::deleteReroute(const QString &toNode, const QString &toPort, int index)
{
    if (const std::optional<NodeGraph> v = view(); v && index >= 0)
        editViewIfChanged(*v, application::withoutReroute(*v, {toNode.toStdString(), toPort.toStdString()}, std::size_t(index)));
}

}
