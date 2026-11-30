#include "node_effects_controller.h"

#include "hikari/application/node_catalogue.h"
#include "hikari/application/node_graph_editing.h"
#include "hikari/application/node_graph_library.h"
#include "hikari/application/plugin_content.h"

#include <QCoreApplication>

#include <algorithm>
#include <fstream>
#include <sstream>

namespace hikari::ui {

using application::NodeGraph;
using application::NodeGraphLibrary;

namespace {

const QString kProject = QStringLiteral("project");
const QString kUser = QStringLiteral("user");
const QString kPlugin = QStringLiteral("plugin");

QString qstr(std::u8string_view s)
{
    return QString::fromUtf8(reinterpret_cast<const char *>(s.data()), qsizetype(s.size()));
}

std::u8string wide(const QString &s)
{
    const QByteArray b = s.toUtf8();
    return std::u8string(b.begin(), b.end());
}

QStringList namesIn(const std::filesystem::path &folder)
{
    QStringList out;
    if (!folder.empty())
        for (const std::u8string &name : NodeGraphLibrary(folder).names())
            out << qstr(name);
    return out;
}

std::vector<application::NodeSpec> everySpec()
{
    std::vector<application::NodeSpec> specs = application::nodeCatalogue();
    for (application::PluginNode &plugin : application::pluginNodes())
        specs.push_back(std::move(plugin.spec));
    return specs;
}

std::string groupIdFor(const NodeGraph &graph, const QString &name)
{
    QString base = name;
    base.replace(QLatin1Char(' '), QLatin1Char('_'));
    return application::freeNodeId(graph, base.toStdString());
}

}

void NodeEffectsController::setProjectFolder(const std::filesystem::path &project)
{
    const std::filesystem::path folder = project.empty() ? project : application::projectNodeGraphFolder(project);
    if (folder == m_projectFolder)
        return;
    m_projectFolder = folder;
    emit libraryChanged();
}

std::filesystem::path NodeEffectsController::libraryFolderOf(const QString &tier) const
{
    return tier == kProject ? m_projectFolder : tier == kUser ? m_libraryFolder : std::filesystem::path();
}

QVariantList NodeEffectsController::library() const
{
    QVariantList out;
    if (hasProjectLibrary())
        out << QVariantMap{{QStringLiteral("tier"), kProject}, {QStringLiteral("graphs"), namesIn(m_projectFolder)}};
    out << QVariantMap{{QStringLiteral("tier"), kUser}, {QStringLiteral("graphs"), namesIn(m_libraryFolder)}};
    return out;
}

QVariantList NodeEffectsController::snippets() const
{
    QVariantList out;
    for (const QString &tier : {kProject, kUser})
        for (const QString &name : namesIn(libraryFolderOf(tier)))
            out << QVariantMap{{QStringLiteral("tier"), tier}, {QStringLiteral("name"), name}};
    for (const application::PluginContentFile &graph : application::pluginContent().graphs)
        out << QVariantMap{{QStringLiteral("tier"), kPlugin},
                           {QStringLiteral("name"), QString::fromStdU16String(graph.file.u16string())},
                           {QStringLiteral("title"), qstr(graph.title)},
                           {QStringLiteral("plugin"), qstr(graph.pluginName)}};
    return out;
}

bool NodeEffectsController::addFromLibrary(const QString &tier, const QString &name)
{
    const std::filesystem::path folder = libraryFolderOf(tier);
    if (folder.empty())
        return false;
    return addLibraryGraph(NodeGraphLibrary(folder).load(wide(name)), wide(name));
}

bool NodeEffectsController::libraryHolds(const QString &tier, const QString &name) const
{
    const std::filesystem::path folder = libraryFolderOf(tier);
    return !folder.empty() && NodeGraphLibrary(folder).contains(wide(name));
}

bool NodeEffectsController::saveToLibrary(const QString &tier)
{
    commit();
    const application::DocumentGraph *g = currentGraph();
    const std::filesystem::path folder = libraryFolderOf(tier);
    if (!g || !m_graph || folder.empty())
        return false;
    const bool saved = NodeGraphLibrary(folder).save(g->name, *m_graph);
    emit libraryChanged();
    if (saved)
        emit confirmed(tier == kProject ? QCoreApplication::translate("HikariSub.NodeEffects", "Saved to this project’s library") : QCoreApplication::translate("HikariSub.NodeEffects", "Saved to your library"), false);
    return saved;
}

QString NodeEffectsController::libraryNameProblem(const QString &tier, const QString &from, const QString &to) const
{
    if (!application::isGraphName(wide(to)))
        return QCoreApplication::translate("HikariSub.NodeEffects", "A graph name can’t be empty, start or end with a space, end with a dot, or hold “karaoke”, a "
                  "comma, a double quote, a control character or any of / \\ : * ? < > |.");
    if (to.compare(from, Qt::CaseInsensitive) != 0 && libraryHolds(tier, to))
        return QCoreApplication::translate("HikariSub.NodeEffects", "Another graph in this library has that name.");
    return {};
}

bool NodeEffectsController::renameInLibrary(const QString &tier, const QString &from, const QString &to)
{
    const std::filesystem::path folder = libraryFolderOf(tier);
    if (folder.empty() || !libraryNameProblem(tier, from, to).isEmpty())
        return false;
    const bool renamed = NodeGraphLibrary(folder).rename(wide(from), wide(to));
    emit libraryChanged();
    return renamed;
}

bool NodeEffectsController::removeFromLibrary(const QString &tier, const QString &name)
{
    const std::filesystem::path folder = libraryFolderOf(tier);
    const bool removed = !folder.empty() && NodeGraphLibrary(folder).remove(wide(name));
    emit libraryChanged();
    return removed;
}

bool NodeEffectsController::moveInLibrary(const QString &tier, const QString &name)
{
    const std::filesystem::path from = libraryFolderOf(tier), to = libraryFolderOf(tier == kProject ? kUser : kProject);
    if (from.empty() || to.empty())
        return false;
    const bool moved = NodeGraphLibrary(from).moveTo(wide(name), NodeGraphLibrary(to));
    emit libraryChanged();
    return moved;
}

std::expected<NodeGraph, application::GraphProblem> NodeEffectsController::snippetGraph(const QString &tier,
                                                                                       const QString &name) const
{
    if (tier != kPlugin) {
        const std::filesystem::path folder = libraryFolderOf(tier);
        if (folder.empty())
            return std::unexpected(application::GraphProblem{{}, {}, "there is no such library"});
        return NodeGraphLibrary(folder).load(wide(name));
    }
    const auto graphs = application::pluginContent().graphs;
    const auto graph = std::ranges::find(graphs, std::filesystem::path(name.toStdU16String()),
                                         &application::PluginContentFile::file);
    std::ifstream in(graph == graphs.end() ? std::filesystem::path() : graph->file, std::ios::binary);
    if (!in)
        return std::unexpected(application::GraphProblem{{}, {}, "the plugin's graph is gone"});
    std::stringstream text;
    text << in.rdbuf();
    return application::parseGraph(text.str());
}

int NodeEffectsController::snippetNodeCount(const QString &tier, const QString &name) const
{
    const auto snippet = snippetGraph(tier, name);
    return snippet ? int(snippet->nodes.size()) : 0;
}

QString NodeEffectsController::addSnippet(const QString &tier, const QString &name, double x, double y)
{
    std::optional<NodeGraph> v = view();
    const auto snippet = snippetGraph(tier, name);
    if (!v || !snippet)
        return {};
    QString title = name;
    if (tier == kPlugin)
        for (const application::PluginContentFile &graph : application::pluginContent().graphs)
            if (graph.file == std::filesystem::path(name.toStdU16String()))
                title = qstr(graph.title);
    const std::string id = groupIdFor(*v, title);
    std::optional<NodeGraph> added = application::withSnippet(std::move(*v), *snippet, id, std::pair(x, y));
    if (!added)
        return {};
    editView(*added);
    setSelection({QString::fromStdString(id)});
    return QString::fromStdString(id);
}

QVariantMap NodeEffectsController::inputsTaking(const QString &portType) const
{
    QVariantMap out;
    const std::optional<application::PortType> from = application::portTypeNamed(portType.toStdString());
    if (!from)
        return out;
    for (const application::NodeSpec &spec : everySpec()) {
        const auto input = std::ranges::find_if(
            spec.inputs, [&](const application::PortSpec &p) { return application::portTypesConnect(*from, p.type); });
        if (input != spec.inputs.end())
            out.insert(QString::fromStdString(spec.id), QString::fromStdString(input->name));
    }
    return out;
}

QVariantMap NodeEffectsController::outputsFeeding(const QString &toNode, const QString &toPort) const
{
    QVariantMap out;
    const std::optional<NodeGraph> v = view();
    if (!v)
        return out;
    const auto node = std::ranges::find(v->nodes, toNode.toStdString(), &application::GraphNode::id);
    if (node == v->nodes.end())
        return out;
    const auto ports = application::nodePorts(*node);
    if (!ports)
        return out;
    const auto input = std::ranges::find(ports->inputs, toPort.toStdString(), &application::PortSpec::name);
    if (input == ports->inputs.end())
        return out;
    for (const application::NodeSpec &spec : everySpec()) {
        const auto output = std::ranges::find_if(spec.outputs, [&](const application::PortSpec &p) {
            return application::portTypesConnect(p.type, input->type);
        });
        if (output != spec.outputs.end())
            out.insert(QString::fromStdString(spec.id), QString::fromStdString(output->name));
    }
    return out;
}

}
