#include "node_catalogue_text.h"
#include "node_effects_controller.h"

#include "hikari/application/guide_links.h"
#include "hikari/application/node_catalogue.h"
#include "hikari/application/node_graph_editing.h"

#include <QUrl>

#include <algorithm>

namespace hikari::ui {

using application::GraphNode;
using application::GraphWire;
using application::NodeGraph;

namespace {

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

}
