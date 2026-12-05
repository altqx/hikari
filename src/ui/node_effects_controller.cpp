#include "node_effects_controller.h"

#include "node_catalogue_text.h"
#include "node_field_values.h"
#include "template_editor_controller.h"

#include "hikari/application/node_graph_editing.h"
#include "hikari/application/plugin_content.h"
#include "hikari/application/script_resolution.h"
#include "hikari/application/template_preview.h"
#include "hikari/application/typesetting_graphs.h"

#include <QCoreApplication>
#include <QRandomGenerator>
#include <QRegularExpression>
#include <QPointF>
#include <QHash>
#include <QSet>

#include <algorithm>
#include <charconv>
#include <chrono>
#include <cmath>
#include <fstream>
#include <limits>
#include <sstream>

namespace hikari::ui {

using application::GraphEnd;
using application::GraphNode;
using application::GraphWire;
using application::NodeGraph;
using json::Json;
using node_fields::fieldJson;
using node_fields::kindName;
using node_fields::variantOf;

namespace {

QString qstr(std::string_view s)
{
    return QString::fromUtf8(s.data(), qsizetype(s.size()));
}

QString qstr(std::u8string_view s)
{
    return QString::fromUtf8(reinterpret_cast<const char *>(s.data()), qsizetype(s.size()));
}

struct NodeExampleText {
    const char *example, *title, *description;
};

constexpr NodeExampleText kExamples[] = {
    {"gradient-strips", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Gradient strips"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Each line cut into eight strips, coloured from pink to blue.")},
    {"ring-of-copies", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Ring of copies"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Eight copies of each syllable on a circle around it, each turned to its place, while it is sung.")},
    {"particle-burst", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Particle burst"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Twelve copies of each syllable fly out to random places around it and fade.")},
    {"audio-pulse", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Audio pulse"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Each syllable grows with how loud the audio is while it is sung. Needs audio open.")},
    {"highlight-flashes", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Highlight flashes"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "An outline flashes on each syllable once for every highlight, as the templater’s multi does.")},
    {"paint-and-cloud", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Paint and cloud"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Syllables marked {\\-paint} fill from red to white, those marked {\\-cloud} rise and blur, and the rest stay in place.")},
    {"text-outlines", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Text outlines"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Each syllable is drawn as a hollow drawing in its style’s font, and its outline thickens while it is sung.")},
    {"striped-letters", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Striped letters"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Each syllable’s letters are cut into thin horizontal stripes, which fade in as it is sung.")},
};

constexpr NodeExampleText kTypesettingTexts[] = {
    {"shake", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Shake"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "One line per frame step, each moved a random distance up to the amplitude from the line’s position.")},
    {"typewriter", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Typewriter"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Each character appears after the one before it, by grapheme cluster, and stays to the line’s end.")},
    {"fade-by-letter", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Fade by letter"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Each character fades in after the one before it.")},
    {"wobble", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Wobble"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "The characters rise and fall in a wave, one line per character and frame step.")},
    {"bounce", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Bounce"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Each character jumps up after the one before it and comes part of the way back down, as myaa.Bounce does.")},
    {"focus-lines", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Focus lines"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Spikes at random angles around the line’s position, drawn again on every frame step.")},
    {"grain", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Grain"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Random characters in the Grain font over each character, in two colours. Needs the Grain font.")},
    {"chromatic-aberration", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Chromatic aberration"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Two coloured copies offset either side of the line, under the line itself.")},
    {"randomove", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Random move"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "The line moves from its position to a random point within the distance.")},
    {"karaoke-to-alpha", QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Karaoke to alpha"),
     QT_TRANSLATE_NOOP("HikariSub.NodeEffects", "Each syllable appears at its karaoke time and stays to the line’s end.")},
};

const NodeExampleText *exampleText(std::string_view example)
{
    if (example.empty())
        return nullptr;
    const auto it = std::ranges::find_if(kExamples, [&](const NodeExampleText &e) { return e.example == example; });
    return it == std::end(kExamples) ? nullptr : &*it;
}

std::string utf8(const QString &s)
{
    return s.toStdString();
}

std::u8string wide(const QString &s)
{
    const QByteArray b = s.toUtf8();
    return std::u8string(b.begin(), b.end());
}

QString number(double v)
{
    char buffer[32];
    const auto [end, ec] = std::to_chars(buffer, buffer + sizeof buffer, v, std::chars_format::general, 6);
    return ec == std::errc() ? QString::fromLatin1(buffer, end - buffer) : QString();
}

QString hexColour(const application::NodeColour &c)
{
    return QStringLiteral("#%1%2%3")
        .arg(c.r, 2, 16, QLatin1Char('0'))
        .arg(c.g, 2, 16, QLatin1Char('0'))
        .arg(c.b, 2, 16, QLatin1Char('0'))
        .toUpper();
}

QString valueText(const application::NodeValue &v)
{
    return std::visit(
        [](const auto &value) -> QString {
            using T = std::decay_t<decltype(value)>;
            if constexpr (std::is_same_v<T, double>)
                return number(value);
            else if constexpr (std::is_same_v<T, bool>)
                return value ? QCoreApplication::translate("HikariSub.NodeEffects", "yes") : QCoreApplication::translate("HikariSub.NodeEffects", "no");
            else if constexpr (std::is_same_v<T, std::string>)
                return qstr(value);
            else if constexpr (std::is_same_v<T, application::NodeColour>)
                return hexColour(value);
            else if constexpr (std::is_same_v<T, application::NodePoint>)
                return QStringLiteral("(%1, %2)").arg(number(value.x), number(value.y));
            else if constexpr (std::is_same_v<T, application::NodeTags>)
                return qstr(value.text);
            else
                return qstr(value.commands);
        },
        v);
}

QString constantText(const Json &j)
{
    if (j.isNumber())
        return number(j.asNumber());
    if (j.isBool())
        return j.asBool() ? QCoreApplication::translate("HikariSub.NodeEffects", "yes") : QCoreApplication::translate("HikariSub.NodeEffects", "no");
    if (j.isString())
        return qstr(j.asString());
    if (j.isArray()) {
        QStringList parts;
        for (const Json &e : j.asArray())
            parts << constantText(e);
        return QStringLiteral("(%1)").arg(parts.join(QStringLiteral(", ")));
    }
    return {};
}

QString portTypeTitle(application::PortType type)
{
    using enum application::PortType;
    switch (type) {
    case Number: return QCoreApplication::translate("HikariSub.NodeEffects", "Number");
    case Text: return QCoreApplication::translate("HikariSub.NodeEffects", "Text");
    case Colour: return QCoreApplication::translate("HikariSub.NodeEffects", "Colour");
    case Alpha: return QCoreApplication::translate("HikariSub.NodeEffects", "Alpha");
    case Time: return QCoreApplication::translate("HikariSub.NodeEffects", "Time");
    case Point: return QCoreApplication::translate("HikariSub.NodeEffects", "Point");
    case Tags: return QCoreApplication::translate("HikariSub.NodeEffects", "Tags");
    case Drawing: return QCoreApplication::translate("HikariSub.NodeEffects", "Drawing");
    case Bool: return QCoreApplication::translate("HikariSub.NodeEffects", "Yes or no");
    case Units: return QCoreApplication::translate("HikariSub.NodeEffects", "Units");
    case Any: return QCoreApplication::translate("HikariSub.NodeEffects", "Value");
    }
    return {};
}

QVariantList portsList(const std::vector<application::PortSpec> &ports)
{
    QVariantList out;
    for (const application::PortSpec &p : ports)
        out << QVariantMap{{QStringLiteral("name"), qstr(p.name)},
                           {QStringLiteral("type"), qstr(application::portTypeName(p.type))}};
    return out;
}

const GraphNode *nodeOf(const NodeGraph &graph, const std::string &id)
{
    const auto it = std::ranges::find(graph.nodes, id, &GraphNode::id);
    return it == graph.nodes.end() ? nullptr : &*it;
}

std::optional<GraphEnd> feeding(const NodeGraph &graph, const std::string &node, const std::string &port)
{
    for (const GraphWire &w : graph.wires)
        if (w.to.node == node && w.to.port == port)
            return w.from;
    return std::nullopt;
}

bool feedsOut(const NodeGraph &graph, const std::string &node, const std::string &port)
{
    return std::ranges::any_of(graph.wires, [&](const GraphWire &w) { return w.from.node == node && w.from.port == port; });
}

QString stripped(std::u8string_view text)
{
    QString out;
    int depth = 0;
    for (const QChar c : qstr(text)) {
        if (c == QLatin1Char('{'))
            ++depth;
        else if (c == QLatin1Char('}') && depth > 0)
            --depth;
        else if (depth == 0)
            out += c;
    }
    return out;
}

constexpr const char *kLua = "lua.code";
constexpr const char *kGroup = "groups.group";
constexpr int kRecentCount = 5;

}

NodeEffectsController::NodeEffectsController(QObject *parent) : QObject(parent)
{
    m_previewTimer.setSingleShot(true);
    m_previewTimer.setInterval(150);
    connect(&m_previewTimer, &QTimer::timeout, this, &NodeEffectsController::runPreview);
    m_commitTimer.setSingleShot(true);
    m_commitTimer.setInterval(800);
    connect(&m_commitTimer, &QTimer::timeout, this, &NodeEffectsController::commit);
    m_applyingTick.setInterval(100);
    connect(&m_applyingTick, &QTimer::timeout, this, &NodeEffectsController::applyingChanged);
    watchClipboard();
}

NodeEffectsController::~NodeEffectsController()
{
    stopPreview();
    stopApplying();
}

void NodeEffectsController::setMeasure(application::TextMeasurePort *measure)
{
    stopPreview();
    m_measure = measure;
}

void NodeEffectsController::setSessionSource(SessionSource source)
{
    m_sessionSource = std::move(source);
}

void NodeEffectsController::retranslate()
{
    emit textsChanged();
    emit graphChanged();
    emit inspectorChanged();
    emit recentChanged();
}

void NodeEffectsController::setLuaNodes(LuaNodesSource source)
{
    m_luaNodes = std::move(source);
    m_checkedMoveExpr.reset();
}

void NodeEffectsController::shareTrustWith(TemplateEditorController *editor)
{
    m_trustOwner = editor;
    connect(editor, &TemplateEditorController::documentTrusted, this, [this] {
        emit changed();
        schedulePreview();
    });
}

void NodeEffectsController::setLibraryFolder(std::filesystem::path folder)
{
    m_libraryFolder = std::move(folder);
    emit libraryChanged();
}

void NodeEffectsController::setEditable(bool editable)
{
    if (m_editable == editable)
        return;
    m_editable = editable;
    emit changed();
}

void NodeEffectsController::setDelays(int previewMs, int commitMs)
{
    m_previewTimer.setInterval(previewMs);
    m_commitTimer.setInterval(commitMs);
}

void NodeEffectsController::setVideoFps(VideoFpsSource source)
{
    m_videoFps = std::move(source);
    m_lastVideoFps = m_videoFps ? m_videoFps() : 0.0;
    emit inspectorChanged();
}

void NodeEffectsController::videoFpsChanged()
{
    const double fps = m_videoFps ? m_videoFps() : 0.0;
    if (fps == m_lastVideoFps)
        return;
    m_lastVideoFps = fps;
    emit inspectorChanged();
}

application::EditSession *NodeEffectsController::session() const
{
    return m_sessionSource ? m_sessionSource() : nullptr;
}

const core::Document *NodeEffectsController::document() const
{
    const auto *s = session();
    return s ? &s->document() : nullptr;
}

const application::DocumentGraph *NodeEffectsController::currentGraph() const
{
    const auto it = std::ranges::find_if(m_graphs, [&](const application::DocumentGraph &g) { return g.line == m_current; });
    return it == m_graphs.end() ? nullptr : &*it;
}

std::optional<NodeGraph> NodeEffectsController::view() const
{
    return m_graph ? application::graphAt(*m_graph, m_path) : std::nullopt;
}

void NodeEffectsController::setShown(bool shown)
{
    if (m_shown == shown)
        return;
    m_shown = shown;
    if (!shown) {
        commit();
        cancelPreview();
        m_previewPending = false;
        m_previewTimer.stop();
        m_compareHeld = false;
        setComparingSource(false);
    } else {
        const auto *s = session();
        m_gridSelection = s ? s->selection().selected : std::set<core::LineId>{};
        refresh();
    }
    emit changed();
    emit previewChanged();
    schedulePreview();
}

void NodeEffectsController::refresh()
{
    const auto *s = session();
    if (s != m_seenSession) {
        dropPending();
        cancelPreview();
        m_previewPending = false;
        m_compareHeld = false;
        setComparingSource(false);
        m_seenSession = s;
        m_seenRevision = 0;
        m_current.reset();
        m_graph.reset();
        m_path.clear();
        m_selection.clear();
        m_source.reset();
        m_sourceSelection.clear();
        m_preview.reset();
        m_cache.clear();
        m_seenActive.reset();
        emit selectionChanged();
    }
    if (m_pending && pendingOverwritten())
        dropPending();
    if (s && s->revision() == m_seenRevision && !m_graphs.empty() == m_current.has_value()) {
        if (followActiveLine()) {
            emit changed();
            emit previewChanged();
            schedulePreview();
        }
        return;
    }
    m_seenRevision = s ? s->revision() : 0;
    reload();
}

std::optional<std::u8string> NodeEffectsController::graphLineText() const
{
    const core::Document *doc = document();
    if (doc && m_current)
        for (const core::LineRecord *l : doc->lines())
            if (l->id == *m_current)
                return l->text;
    return std::nullopt;
}

bool NodeEffectsController::pendingOverwritten() const
{
    const auto *s = session();
    return !s || s->serial() != m_pendingSession || graphLineText() != m_pendingBase;
}

void NodeEffectsController::dropPending()
{
    m_commitTimer.stop();
    m_pending = false;
    m_pendingBase.reset();
}

std::optional<core::LineId> NodeEffectsController::activeSource() const
{
    const auto *s = session();
    const std::optional<core::LineId> active = s ? s->selection().active : std::nullopt;
    const application::DocumentGraph *g = currentGraph();
    if (!active || !g)
        return std::nullopt;
    if (std::ranges::find(m_sources, *active) != m_sources.end())
        return active;
    if (!typesetting())
        return std::nullopt;
    for (const core::LineRecord *l : s->document().lines()) {
        if (l->id != *active)
            continue;
        if (application::isGeneratedBy(*l, g->name) && l->generatedFrom.value != 0 &&
            std::ranges::find(m_sources, l->generatedFrom) != m_sources.end())
            return l->generatedFrom;
        if (m_sources.empty() && application::isTypesettingSource(*l))
            return active;
    }
    return std::nullopt;
}

bool NodeEffectsController::followActiveLine()
{
    const auto *s = session();
    const std::optional<core::LineId> active = s ? s->selection().active : std::nullopt;
    if (active == std::exchange(m_seenActive, active))
        return false;
    const std::optional<core::LineId> source = activeSource();
    if (!source || source == m_source)
        return false;
    m_source = source;
    return true;
}

void NodeEffectsController::reload()
{
    const core::Document *doc = document();
    m_graphs = doc ? application::documentGraphs(*doc) : std::vector<application::DocumentGraph>{};
    if (!currentGraph())
        m_current = m_graphs.empty() ? std::nullopt : std::optional(m_graphs.front().line);
    m_unreadable.clear();
    m_newerFormat = false;
    if (!m_pending) {
        const application::DocumentGraph *g = currentGraph();
        if (g && g->graph) {
            m_graph = application::laidOutGraph(*g->graph);
        } else {
            m_graph.reset();
            if (g) {
                m_unreadable = qstr(g->graph.error().message);
                const core::LineRecord *line = nullptr;
                for (const core::LineRecord *l : doc->lines())
                    if (l->id == g->line)
                        line = l;
                const std::u8string &text = line->text;
                if (const auto j = Json::parse(std::string_view(reinterpret_cast<const char *>(text.data()), text.size()));
                    j && j->isObject())
                    if (const Json *format = j->find("format"); format && format->isNumber())
                        m_newerFormat = format->asNumber() > application::kNodeGraphFormat;
            }
        }
    }
    if (!view())
        m_path.clear();
    const std::optional<NodeGraph> v = view();
    const qsizetype before = m_selection.size();
    m_selection.removeIf([&](const QString &id) { return !v || !nodeOf(*v, utf8(id)); });
    if (m_selection.size() != before)
        emit selectionChanged();
    updateSources();
    emit changed();
    emit graphChanged();
    emit inspectorChanged();
    schedulePreview();
}

void NodeEffectsController::updateSources()
{
    m_sources.clear();
    m_candidates.clear();
    if (document() && currentGraph()) {
        const Choice &c = resolvedChoice();
        for (const core::LineRecord *l : candidateLines()) {
            m_candidates.push_back(l->id);
            if (c.lines.contains(l->id) == typesetting())
                m_sources.push_back(l->id);
        }
    }
    if (!m_source || std::ranges::find(m_candidates, *m_source) == m_candidates.end())
        m_source = m_sources.empty() ? activeSource() : std::optional(m_sources.front());
    followActiveLine();
    const std::set<core::LineId> candidates(m_candidates.begin(), m_candidates.end());
    std::erase_if(m_sourceSelection, [&](core::LineId id) { return !candidates.contains(id); });
}

void NodeEffectsController::setTargetLines(std::set<core::LineId> lines)
{
    m_sourceSelection.clear();
    m_seenActive.reset();
    refresh();
    if (!typesetting())
        for (const application::DocumentGraph &g : m_graphs)
            if (g.graph && g.graph->target == application::GraphTarget::Lines) {
                setCurrent(g.line.value);
                break;
            }
    if (typesetting())
        changeChoice([&](std::set<core::LineId> &chosen) { chosen.insert(lines.begin(), lines.end()); });
    else
        m_targets = std::move(lines);
    emit changed();
    schedulePreview();
}

QVariantList NodeEffectsController::graphs() const
{
    QVariantList out;
    for (const application::DocumentGraph &g : m_graphs)
        out << QVariantMap{{QStringLiteral("line"), qulonglong(g.line.value)},
                           {QStringLiteral("name"), qstr(g.name)},
                           {QStringLiteral("style"), qstr(g.style)},
                           {QStringLiteral("readable"), g.graph.has_value()}};
    return out;
}

void NodeEffectsController::setCurrent(qulonglong id)
{
    if (current() == id)
        return;
    commit();
    if (std::ranges::none_of(m_graphs, [&](const application::DocumentGraph &g) { return g.line.value == id; }))
        return;
    m_current = core::LineId{id};
    m_path.clear();
    m_selection.clear();
    m_seenActive.reset();
    dismissExportNotice();
    m_compareHeld = false;
    setComparingSource(false);
    emit selectionChanged();
    reload();
}

QString NodeEffectsController::name() const
{
    const application::DocumentGraph *g = currentGraph();
    return g ? qstr(g->name) : QString();
}

QString NodeEffectsController::style() const
{
    const application::DocumentGraph *g = currentGraph();
    return g ? qstr(g->style) : QString();
}

QStringList NodeEffectsController::styles() const
{
    QStringList out;
    if (const core::Document *doc = document())
        for (const auto &section : doc->sections())
            for (const auto &record : section.records)
                if (const auto *style = std::get_if<core::StyleRecord>(&record); style && !style->fields.empty())
                    out << qstr(style->fields.front());
    return out;
}

QStringList NodeEffectsController::path() const
{
    QStringList out;
    for (const std::string &id : m_path)
        out << qstr(id);
    return out;
}

QVariantList NodeEffectsController::nodes() const
{
    QVariantList out;
    const std::optional<NodeGraph> v = view();
    if (!v)
        return out;
    const auto rank = [](const QString &s) {
        return s == QStringLiteral("error") ? 3 : s == QStringLiteral("info") ? 1 : 2;
    };
    QHash<QString, QString> problemSeverity;
    for (const QVariant &p : problems()) {
        const QVariantMap row = p.toMap();
        const QString nodeId = row.value(QStringLiteral("viewNode")).toString();
        const QString raw = row.value(QStringLiteral("severity")).toString();
        const QString sev = raw.isEmpty() ? QStringLiteral("warning") : raw;
        if (!problemSeverity.contains(nodeId) || rank(sev) > rank(problemSeverity.value(nodeId)))
            problemSeverity.insert(nodeId, sev);
    }
    for (const GraphNode &n : v->nodes) {
        const application::NodeSpec *spec = application::nodeSpec(n.type);
        const auto ports = application::nodePorts(n);
        QVariantList inputs, outputs;
        if (ports) {
            for (const application::PortSpec &p : ports->inputs) {
                const bool wired = feeding(*v, n.id, p.name).has_value();
                if (!wired && !application::readsInput(n, p.name))
                    continue;
                const application::FieldSpec *field = spec ? application::fieldSpec(*spec, p.name) : nullptr;
                const bool hasField = field != nullptr;
                const bool shown = hasField && std::ranges::contains(n.shown, p.name);
                inputs << QVariantMap{{QStringLiteral("name"), qstr(p.name)},
                                      {QStringLiteral("type"), qstr(application::portTypeName(p.type))},
                                      {QStringLiteral("typeTitle"), portTypeTitle(p.type)},
                                      {QStringLiteral("wired"), wired},
                                      {QStringLiteral("constant"),
                                       wired || !hasField ? QString() : constantText(application::nodeField(n, p.name))},
                                      {QStringLiteral("changed"), hasField && n.fields.find(p.name) != nullptr},
                                      {QStringLiteral("fallback"),
                                       hasField ? constantText(application::nodeField(GraphNode{n.id, n.type}, p.name))
                                                : QString()},
                                      {QStringLiteral("hasField"), hasField},
                                      {QStringLiteral("shown"), shown},
                                      {QStringLiteral("field"), shown && !wired ? shownFieldRow(*v, n, *field) : QVariantMap()}};
            }
            for (const application::PortSpec &p : ports->outputs)
                outputs << QVariantMap{{QStringLiteral("name"), qstr(p.name)},
                                       {QStringLiteral("type"), qstr(application::portTypeName(p.type))},
                                       {QStringLiteral("typeTitle"), portTypeTitle(p.type)},
                                       {QStringLiteral("wired"), feedsOut(*v, n.id, p.name)}};
        } else {
            QStringList seenIn, seenOut;
            for (const GraphWire &w : v->wires) {
                if (w.to.node == n.id && !seenIn.contains(qstr(w.to.port))) {
                    seenIn << qstr(w.to.port);
                    inputs << QVariantMap{{QStringLiteral("name"), qstr(w.to.port)}, {QStringLiteral("type"), QStringLiteral("Any")},
                                          {QStringLiteral("wired"), true}, {QStringLiteral("constant"), QString()}};
                }
                if (w.from.node == n.id && !seenOut.contains(qstr(w.from.port))) {
                    seenOut << qstr(w.from.port);
                    outputs << QVariantMap{{QStringLiteral("name"), qstr(w.from.port)},
                                           {QStringLiteral("type"), QStringLiteral("Any")}, {QStringLiteral("wired"), true}};
                }
            }
        }
        QVariantList fieldRows;
        for (const application::FieldSpec *f : application::cardFields(n)) {
            const Json value = application::nodeField(n, f->name);
            QString text = constantText(value);
            if (n.type == "tags.tags" && f->name == "tags" && value.isArray()) {
                QStringList names;
                for (const Json &row : value.asArray())
                    if (const Json *tag = row.isObject() ? row.find("tag") : nullptr; tag && tag->isString())
                        names << QLatin1Char('\\') + qstr(tag->asString());
                text = names.join(QStringLiteral(" "));
            }
            fieldRows << QVariantMap{{QStringLiteral("name"), qstr(f->name)},
                                     {QStringLiteral("kind"), kindName(f->kind)},
                                     {QStringLiteral("text"), text},
                                     {QStringLiteral("value"), variantOf(value)}};
        }
        QString title = nodeTitle(n.type);
        if (n.type == "tags.tag")
            title += QStringLiteral(" \\") + constantText(application::nodeField(n, "tag"));
        const auto [x, y] = n.at.value_or(std::pair(0.0, 0.0));
        const QString sev = problemSeverity.value(qstr(n.id));
        out << QVariantMap{{QStringLiteral("id"), qstr(n.id)},
                           {QStringLiteral("type"), qstr(n.type)},
                           {QStringLiteral("title"), title},
                           {QStringLiteral("fields"), fieldRows},
                           {QStringLiteral("code"), n.type == kLua
                                                        ? constantText(application::nodeField(n, "code"))
                                                        : application::isLuaNode(n)
                                                              ? constantText(application::nodeField(n, "path_expression"))
                                                              : QString()},
                           {QStringLiteral("known"), spec != nullptr},
                           {QStringLiteral("group"), n.type == kGroup},
                           {QStringLiteral("lua"), application::isLuaNode(n)},
                           {QStringLiteral("folds"), application::foldsUnwiredOutputs(n)},
                           {QStringLiteral("x"), x},
                           {QStringLiteral("y"), y},
                           {QStringLiteral("problem"), !sev.isEmpty()},
                           {QStringLiteral("problemSeverity"), sev},
                           {QStringLiteral("bypass"), n.bypass},
                           {QStringLiteral("collapsed"), n.collapsed},
                           {QStringLiteral("inputs"), inputs},
                           {QStringLiteral("outputs"), outputs}};
    }
    return out;
}

QVariantList NodeEffectsController::wires() const
{
    QVariantList out;
    const std::optional<NodeGraph> v = view();
    if (!v)
        return out;
    for (const GraphWire &w : v->wires) {
        QString type = QStringLiteral("Any");
        if (const GraphNode *from = nodeOf(*v, w.from.node))
            if (const auto ports = application::nodePorts(*from))
                for (const application::PortSpec &p : ports->outputs)
                    if (p.name == w.from.port)
                        type = qstr(application::portTypeName(p.type));
        QVariantList via;
        for (const auto &[x, y] : w.via)
            via << QPointF(x, y);
        out << QVariantMap{{QStringLiteral("fromNode"), qstr(w.from.node)}, {QStringLiteral("fromPort"), qstr(w.from.port)},
                           {QStringLiteral("toNode"), qstr(w.to.node)},     {QStringLiteral("toPort"), qstr(w.to.port)},
                           {QStringLiteral("type"), type},                  {QStringLiteral("via"), via}};
    }
    return out;
}

QVariantMap NodeEffectsController::problemRow(const std::string &node, const std::string &port,
                                              const std::string &message, const QString &severity) const
{
    std::string prefix;
    for (const std::string &id : m_path)
        prefix += id + "/";
    QString viewNode;
    if (node.starts_with(prefix) && node.size() > prefix.size()) {
        const std::string rest = node.substr(prefix.size());
        viewNode = qstr(rest.substr(0, rest.find('/')));
    }
    return {{QStringLiteral("node"), qstr(node)},
            {QStringLiteral("viewNode"), viewNode},
            {QStringLiteral("port"), qstr(port)},
            {QStringLiteral("message"), qstr(message)},
            {QStringLiteral("severity"), severity}};
}

QVariantList NodeEffectsController::problems() const
{
    QVariantList out;
    if (!m_graph)
        return out;
    const auto add = [&](const std::string &node, const std::string &port, const std::string &message,
                         const QString &severity) {
        out << problemRow(node, port, message, severity);
    };
    const std::vector<application::GraphProblem> found = application::validateGraph(*m_graph);
    for (const application::GraphProblem &p : found)
        add(p.node, p.port, p.message, QStringLiteral("error"));
    if (found.empty()) {
        const auto severityName = [](application::ProblemSeverity s) {
            switch (s) {
            case application::ProblemSeverity::Error: return QStringLiteral("error");
            case application::ProblemSeverity::Warning: return QStringLiteral("warning");
            case application::ProblemSeverity::Info:
            case application::ProblemSeverity::Hint: return QStringLiteral("info");
            }
            return QStringLiteral("warning");
        };
        for (const application::NodeEffectProblem &p : m_runProblems)
            add(p.node, {}, p.message, m_runFailed ? QStringLiteral("error") : severityName(p.severity));
    }
    return out;
}

void NodeEffectsController::setSelection(const QStringList &nodes)
{
    if (m_selection == nodes)
        return;
    m_selection = nodes;
    emit selectionChanged();
    emit inspectorChanged();
}

QVariantMap NodeEffectsController::inspector() const
{
    const std::optional<NodeGraph> v = view();
    const GraphNode *n = v && !m_selection.isEmpty() ? nodeOf(*v, utf8(m_selection.front())) : nullptr;
    if (!n)
        return {};
    const application::NodeSpec *spec = application::nodeSpec(n->type);
    const auto ports = application::nodePorts(*n);
    const auto fromText = [&](const std::string &port) -> QString {
        const auto from = feeding(*v, n->id, port);
        return from ? QStringLiteral("%1 › %2").arg(qstr(from->node), qstr(from->port)) : QString();
    };
    QVariantList fields;
    QStringList fieldNames;
    if (spec)
        for (const application::FieldSpec &f : spec->fields) {
            fieldNames << qstr(f.name);
            QStringList choices;
            for (const std::string &c : f.choices)
                choices << qstr(c);
            fields << QVariantMap{{QStringLiteral("name"), qstr(f.name)},
                                  {QStringLiteral("kind"), kindName(f.kind)},
                                  {QStringLiteral("value"), variantOf(application::nodeField(*n, f.name))},
                                  {QStringLiteral("choices"), choices},
                                  {QStringLiteral("minimum"), f.minimum ? QVariant(*f.minimum) : QVariant()},
                                  {QStringLiteral("maximum"), f.maximum ? QVariant(*f.maximum) : QVariant()},
                                  {QStringLiteral("summary"), nodeFieldSummary(n->type, f.name)},
                                  {QStringLiteral("from"), fromText(f.name)}};
        }
    QVariantList inputs, outputs, values;
    if (ports) {
        for (const application::PortSpec &p : ports->inputs)
            if (!fieldNames.contains(qstr(p.name)))
                inputs << QVariantMap{{QStringLiteral("name"), qstr(p.name)},
                                      {QStringLiteral("type"), qstr(application::portTypeName(p.type))},
                                      {QStringLiteral("typeTitle"), portTypeTitle(p.type)},
                                      {QStringLiteral("from"), fromText(p.name)}};
        std::string full;
        for (const std::string &id : m_path)
            full += id + "/";
        full += n->id;
        const auto traced = m_trace.values.find(full);
        for (const application::PortSpec &p : ports->outputs) {
            outputs << QVariantMap{{QStringLiteral("name"), qstr(p.name)},
                                   {QStringLiteral("type"), qstr(application::portTypeName(p.type))},
                                   {QStringLiteral("typeTitle"), portTypeTitle(p.type)}};
            if (traced != m_trace.values.end())
                if (const auto value = traced->second.find(p.name); value != traced->second.end())
                    values << QVariantMap{{QStringLiteral("port"), qstr(p.name)},
                                          {QStringLiteral("text"), valueText(value->second)}};
        }
    }
    QVariantList warnings;
    for (const QVariant &p : problems())
        if (p.toMap().value(QStringLiteral("viewNode")).toString() == qstr(n->id))
            warnings << p;
    QVariantMap emitted;
    if (m_preview)
        for (const application::EmitReport &e : m_preview->emits)
            if (e.node == n->id && m_path.empty())
                emitted = {{QStringLiteral("lines"), qulonglong(e.generated)}, {QStringLiteral("ms"), e.seconds * 1000}};
    return {{QStringLiteral("id"), qstr(n->id)},
            {QStringLiteral("type"), qstr(n->type)},
            {QStringLiteral("title"), nodeTitle(n->type)},
            {QStringLiteral("summary"), nodeSummary(n->type)},
            {QStringLiteral("known"), spec != nullptr},
            {QStringLiteral("category"), spec ? nodeCategoryTitle(spec->category) : QString()},
            {QStringLiteral("group"), n->type == kGroup},
            {QStringLiteral("lua"), application::isLuaNode(*n)},
            {QStringLiteral("random"), spec && application::fieldSpec(*spec, "seed") != nullptr},
            {QStringLiteral("graphSeed"), m_graph ? qint64(m_graph->seed) : 0},
            {QStringLiteral("fields"), fields},
            {QStringLiteral("inputs"), inputs},
            {QStringLiteral("outputs"), outputs},
            {QStringLiteral("values"), values},
            {QStringLiteral("valuesLine"), sourceNumber()},
            {QStringLiteral("warnings"), warnings},
            {QStringLiteral("emitted"), emitted}};
}

QVariantList NodeEffectsController::catalogue()
{
    QVariantList out;
    std::vector<application::NodeSpec> specs = application::nodeCatalogue();
    QHash<QString, QString> pluginNames;
    for (application::PluginNode &plugin : application::pluginNodes()) {
        pluginNames.insert(qstr(plugin.spec.id), qstr(plugin.pluginName));
        specs.push_back(std::move(plugin.spec));
    }
    for (const application::NodeSpec &spec : specs)
        out << QVariantMap{{QStringLiteral("type"), qstr(spec.id)},
                           {QStringLiteral("title"), nodeTitle(spec.id)},
                           {QStringLiteral("category"), qstr(spec.category)},
                           {QStringLiteral("categoryTitle"), nodeCategoryTitle(spec.category)},
                           {QStringLiteral("summary"), nodeSummary(spec.id)},
                           {QStringLiteral("inputs"), portsList(spec.inputs)},
                           {QStringLiteral("outputs"), portsList(spec.outputs)},
                           {QStringLiteral("insideGroups"), spec.id == "groups.input" || spec.id == "groups.output"},
                           {QStringLiteral("lua"), spec.id == kLua},
                           {QStringLiteral("plugin"), pluginNames.value(qstr(spec.id))}};
    return out;
}

QVariantList NodeEffectsController::recent() const
{
    QVariantList out;
    for (const QString &type : m_recent)
        out << QVariantMap{{QStringLiteral("type"), type}, {QStringLiteral("title"), nodeTitle(utf8(type))}};
    return out;
}

void NodeEffectsController::addRecent(const QString &type)
{
    m_recent.removeAll(type);
    m_recent.prepend(type);
    while (m_recent.size() > kRecentCount)
        m_recent.removeLast();
    emit recentChanged();
}

QVariantList NodeEffectsController::presets()
{
    QVariantList out;
    const QVariantList templates = TemplateEditorController::presets();
    const auto graphs = application::nodeGraphPresets();
    for (int i = 0; i < int(graphs.size()); ++i) {
        if (const NodeExampleText *example = exampleText(graphs[std::size_t(i)].example)) {
            out << QVariantMap{
                {QStringLiteral("index"), i},
                {QStringLiteral("title"), QCoreApplication::translate("HikariSub.NodeEffects", example->title)},
                {QStringLiteral("description"),
                 QCoreApplication::translate("HikariSub.NodeEffects", example->description)}};
            continue;
        }
        const QString file = qstr(graphs[std::size_t(i)].templateFile);
        for (const QVariant &t : templates)
            if (t.toMap().value(QStringLiteral("file")).toString() == file)
                out << QVariantMap{{QStringLiteral("index"), i},
                                   {QStringLiteral("title"), t.toMap().value(QStringLiteral("title"))},
                                   {QStringLiteral("description"), t.toMap().value(QStringLiteral("description"))}};
    }
    return out;
}

QVariantList NodeEffectsController::typesettingPresets()
{
    QVariantList out;
    const auto graphs = application::typesettingGraphs();
    for (int i = 0; i < int(graphs.size()); ++i) {
        const std::string_view id = graphs[std::size_t(i)].id;
        const auto text = std::ranges::find_if(kTypesettingTexts, [&](const NodeExampleText &t) { return t.example == id; });
        if (text == std::end(kTypesettingTexts))
            continue;
        out << QVariantMap{{QStringLiteral("index"), i},
                           {QStringLiteral("title"), QCoreApplication::translate("HikariSub.NodeEffects", text->title)},
                           {QStringLiteral("description"),
                            QCoreApplication::translate("HikariSub.NodeEffects", text->description)}};
    }
    return out;
}

QVariantList NodeEffectsController::pluginLibrary()
{
    QVariantList out;
    const auto graphs = application::pluginContent().graphs;
    for (auto from = graphs.begin(); from != graphs.end();) {
        const auto to = std::find_if(from, graphs.end(), [&](const auto &graph) { return graph.plugin != from->plugin; });
        QVariantList group;
        for (auto graph = from; graph != to; ++graph)
            group << QVariantMap{{QStringLiteral("title"), qstr(graph->title)},
                                 {QStringLiteral("file"), QString::fromStdU16String(graph->file.u16string())}};
        out << QVariantMap{{QStringLiteral("name"), qstr(from->pluginName)}, {QStringLiteral("graphs"), group}};
        from = to;
    }
    return out;
}

QVariantList NodeEffectsController::sources() const
{
    QVariantList out;
    const core::Document *doc = document();
    if (!doc)
        return out;
    const std::set<core::LineId> candidates(m_candidates.begin(), m_candidates.end()),
        chosen(m_sources.begin(), m_sources.end());
    const auto lines = doc->lines();
    out.reserve(qsizetype(candidates.size()));
    for (std::size_t row = 0; row < lines.size(); ++row) {
        const core::LineRecord *l = lines[row];
        if (!candidates.contains(l->id))
            continue;
        out << QVariantMap{{QStringLiteral("line"), qulonglong(l->id.value)},
                           {QStringLiteral("chosen"), chosen.contains(l->id)},
                           {QStringLiteral("actor"), qstr(l->actor)},
                           {QStringLiteral("number"), int(row) + 1},
                           {QStringLiteral("text"), stripped(l->text)},
                           {QStringLiteral("style"), qstr(l->style)},
                           {QStringLiteral("startMs"), qint64(l->start.value.microseconds() / 1000)},
                           {QStringLiteral("endMs"), qint64(l->end.value.microseconds() / 1000)},
                           {QStringLiteral("selected"), m_sourceSelection.contains(l->id)}};
    }
    return out;
}

void NodeEffectsController::setSource(qulonglong id)
{
    if (source() == id || std::ranges::none_of(m_candidates, [&](core::LineId l) { return l.value == id; }))
        return;
    m_source = core::LineId{id};
    emit changed();
    emit previewChanged();
    schedulePreview();
}

QVariantList NodeEffectsController::sourceSelection() const
{
    QVariantList out;
    for (const core::LineId id : m_sourceSelection)
        out << qulonglong(id.value);
    return out;
}

void NodeEffectsController::setSourceSelection(const QVariantList &ids)
{
    std::set<core::LineId> chosen;
    for (const QVariant &v : ids)
        if (const core::LineId id{v.toULongLong()}; std::ranges::find(m_candidates, id) != m_candidates.end())
            chosen.insert(id);
    if (chosen == m_sourceSelection)
        return;
    m_sourceSelection = std::move(chosen);
    emit changed();
}

int NodeEffectsController::sourceNumber() const
{
    const core::Document *doc = document();
    if (!doc || !m_source)
        return 0;
    const auto lines = doc->lines();
    const auto it = std::ranges::find_if(lines, [&](const core::LineRecord *l) { return l->id == *m_source; });
    return it == lines.end() ? 0 : int(it - lines.begin()) + 1;
}

int NodeEffectsController::sourceStartMs() const
{
    const core::Document *doc = document();
    if (doc && m_source)
        for (const core::LineRecord *l : doc->lines())
            if (l->id == *m_source)
                return int(l->start.value.microseconds() / 1000);
    return 0;
}

int NodeEffectsController::sourceEndMs() const
{
    const core::Document *doc = document();
    if (doc && m_source)
        for (const core::LineRecord *l : doc->lines())
            if (l->id == *m_source)
                return int(l->end.value.microseconds() / 1000);
    return 0;
}

QVariantList NodeEffectsController::previewLines() const
{
    QVariantList out;
    if (!m_preview || !trusted())
        return out;
    for (const core::LineRecord &l : m_preview->lines)
        out << QVariantMap{{QStringLiteral("layer"), qint64(l.layer.value)},
                           {QStringLiteral("startMs"), qint64(l.start.value.microseconds() / 1000)},
                           {QStringLiteral("endMs"), qint64(l.end.value.microseconds() / 1000)},
                           {QStringLiteral("style"), qstr(l.style)},
                           {QStringLiteral("text"), qstr(l.text)}};
    return out;
}

void NodeEffectsController::setPreviewOnVideo(bool on)
{
    if (m_previewOnVideo == on)
        return;
    m_previewOnVideo = on;
    if (!on) {
        m_compareHeld = false;
        setComparingSource(false);
    }
    emit changed();
    emit previewChanged();
    emit videoChanged();
}

bool NodeEffectsController::videoPreview() const
{
    return m_shown && m_previewOnVideo && m_preview && m_source && trusted();
}

qint64 NodeEffectsController::compareNowMs() const
{
    if (m_compareClock)
        return m_compareClock();
    return std::chrono::duration_cast<std::chrono::milliseconds>(
               std::chrono::steady_clock::now().time_since_epoch())
        .count();
}

void NodeEffectsController::setComparingSource(bool on)
{
    const bool next = on && videoPreview();
    if (m_comparingSource == next)
        return;
    m_comparingSource = next;
    emit compareChanged();
    emit previewChanged();
    emit videoChanged();
}

void NodeEffectsController::compareKeyPressed(bool autoRepeat)
{
    if (autoRepeat || m_compareHeld || !videoPreview())
        return;
    m_compareHeld = true;
    m_compareWasOn = m_comparingSource;
    m_comparePressedMs = compareNowMs();
    setComparingSource(true);
}

void NodeEffectsController::compareKeyReleased(bool autoRepeat)
{
    if (autoRepeat || !m_compareHeld)
        return;
    m_compareHeld = false;
    constexpr qint64 kCompareHoldMs = 300;
    const bool held = compareNowMs() - m_comparePressedMs >= kCompareHoldMs;
    setComparingSource(held ? false : !m_compareWasOn);
}

void NodeEffectsController::cancelCompareHold()
{
    if (!m_compareHeld)
        return;
    m_compareHeld = false;
    setComparingSource(m_compareWasOn);
}

void NodeEffectsController::videoTimeChanged(qint64 ms)
{
    if (!m_shown || !m_previewOnVideo || !m_graph || m_sources.empty())
        return;
    const core::Document *doc = document();
    if (!doc)
        return;
    const core::DocumentTime at(ms * 1000);
    std::optional<core::LineId> found;
    for (const core::LineRecord *l : doc->lines())
        if (l->start.value <= at && at < l->end.value &&
            std::ranges::find(m_sources, l->id) != m_sources.end()) {
            found = l->id;
            break;
        }
    if (!found || found == m_source)
        return;
    m_source = *found;
    emit changed();
    emit previewChanged();
    cancelPreview();
    m_previewTimer.stop();
    runPreview();
}

QSize NodeEffectsController::previewResolution() const
{
    if (!m_preview || !m_preview->resolution || !trusted())
        return {};
    return {m_preview->resolution->width, m_preview->resolution->height};
}

void NodeEffectsController::setScriptResolution()
{
    auto *s = session();
    const QSize size = previewResolution();
    if (!s || size.isEmpty())
        return;
    commit();
    (void)application::setScriptResolution(*s, {size.width(), size.height()});
    refresh();
}

QString NodeEffectsController::previewBlocked() const
{
    if (!m_shown || !m_previewOnVideo || !m_graph)
        return {};
    if (!m_source)
        return QStringLiteral("noSource");
    if (!trusted())
        return QStringLiteral("untrusted");
    if (!m_preview && (hasRunErrors() || !application::validateGraph(*m_graph).empty()))
        return QStringLiteral("problems");
    if (m_sources.empty())
        return QStringLiteral("noSource");
    return {};
}

std::optional<core::Document> NodeEffectsController::videoDocument(const core::Document &doc) const
{
    if (!videoPreview())
        return std::nullopt;
    core::Document out = doc;
    std::int64_t from = std::numeric_limits<std::int64_t>::max(), to = std::numeric_limits<std::int64_t>::min();
    for (const core::LineRecord *l : doc.lines())
        if (l->id == *m_source) {
            from = std::min<std::int64_t>(from, l->start.value.microseconds() / 1000);
            to = std::max<std::int64_t>(to, l->end.value.microseconds() / 1000);
            break;
        }
    for (const core::LineRecord &l : m_preview->lines) {
        from = std::min<std::int64_t>(from, l.start.value.microseconds() / 1000);
        to = std::max<std::int64_t>(to, l.end.value.microseconds() / 1000);
    }
    const std::u8string &name = m_preview->name;
    out.removeLinesIf([&](const core::LineRecord &l) {
        if (!application::isGeneratedBy(l, name))
            return false;
        if (l.generatedFrom.value != 0)
            return l.generatedFrom == *m_source;
        return l.start.value.microseconds() / 1000 < to && l.end.value.microseconds() / 1000 > from;
    });
    if (m_comparingSource) {
        out.editLine(*m_source, [](core::LineRecord &line) { line.comment = false; });
        return out;
    }
    for (const core::LineId id : m_preview->applied)
        out.editLine(id, [](core::LineRecord &line) { line.comment = true; });
    if (m_preview->resolution)
        application::stampScriptResolution(out, *m_preview->resolution);
    for (const auto &fields : m_preview->styles)
        out.appendStyle(fields);
    for (core::LineRecord l : m_preview->lines)
        out.appendLine(std::move(l));
    return out;
}

bool NodeEffectsController::hasLua() const
{
    if (!m_graph)
        return false;
    const auto flat = application::flattenGraph(*m_graph);
    return flat && std::ranges::any_of(flat->nodes, [](const GraphNode &n) { return application::isLuaNode(n); });
}

bool NodeEffectsController::hasPluginNodes() const
{
    if (!m_graph)
        return false;
    const auto flat = application::flattenGraph(*m_graph);
    return flat && std::ranges::any_of(flat->nodes, [](const GraphNode &n) {
               return application::pluginOfNodeType(n.type).has_value();
           });
}

bool NodeEffectsController::drawsText() const
{
    if (!m_graph)
        return false;
    const auto flat = application::flattenGraph(*m_graph);
    return flat && std::ranges::any_of(flat->nodes, [](const GraphNode &n) { return n.type == "drawings.text"; });
}

bool NodeEffectsController::trusted() const
{
    return !hasLua() || (m_trustOwner && m_trustOwner->trusted());
}

void NodeEffectsController::trustDocument()
{
    if (m_trustOwner && !trusted())
        m_trustOwner->trustDocument();
}

bool NodeEffectsController::editKeepingTrust(const std::function<bool()> &edit)
{
    return m_trustOwner ? m_trustOwner->editKeepingTrust(edit) : edit();
}

bool NodeEffectsController::canApply() const
{
    return !m_sources.empty() && canRun() && !m_applying;
}

bool NodeEffectsController::canApplySelected() const
{
    return canApply() && !m_sourceSelection.empty();
}

application::NodeEffectOptions NodeEffectsController::options() const
{
    application::NodeEffectOptions o;
    o.measure = m_measure;
    o.trustLua = trusted();
    if (m_luaNodes && ((o.trustLua && hasLua()) || hasPluginNodes()))
        o.lua = m_luaNodes();
    o.cache = const_cast<application::NodeEffectCache *>(&m_cache);
    if (const auto *s = session())
        o.newDocument = s->isNewDocument();
    if (m_audio)
        o.audio = m_audio();
    if (m_glyphs && drawsText())
        o.glyphs = m_glyphs();
    return o;
}

void NodeEffectsController::cancelPreview()
{
    ++m_previewGeneration;
    if (m_previewJob)
        m_previewJob->progress.stop = true;
}

void NodeEffectsController::stopPreview()
{
    cancelPreview();
    m_previewPending = false;
    m_previewTimer.stop();
    if (m_previewThread.joinable())
        m_previewThread.join();
    m_previewJob.reset();
}

void NodeEffectsController::schedulePreview()
{
    cancelPreview();
    if (m_shown)
        m_previewTimer.start();
}

void NodeEffectsController::runPreview()
{
    if (m_applying)
        return;
    const core::Document *doc = document();
    const application::DocumentGraph *g = currentGraph();
    if (!m_shown || !doc || !g || !m_graph || !m_source) {
        cancelPreview();
        m_previewPending = false;
        const bool had = m_preview.has_value();
        m_preview.reset();
        m_trace = {};
        m_runProblems.clear();
        m_runFailed = false;
        m_compareHeld = false;
        setComparingSource(false);
        emit previewChanged();
        if (had)
            emit videoChanged();
        return;
    }
    if (m_previewJob) {
        cancelPreview();
        m_previewPending = true;
        return;
    }
    auto job = std::make_shared<PreviewJob>();
    job->generation = ++m_previewGeneration;
    m_previewJob = job;
    m_previewPending = false;
    application::NodeEffectOptions o = options();
    o.sources = std::set<core::LineId>{*m_source};
    o.threads = 1;
    m_previewThread = std::jthread([this, job, document = *doc, name = g->name, style = g->style,
                                    graph = *m_graph, o = std::move(o)]() mutable {
        o.progress = &job->progress;
        application::NodeEffectRun run = application::runNodeEffect(document, name, style, graph, o);
        application::NodeValueTrace trace;
        if (!job->progress.stop && run.ran && !run.hasErrors()) {
            o.cache = nullptr;
            o.trace = &trace;
            application::runNodeEffect(document, name, style, graph, o);
        }
        QMetaObject::invokeMethod(
            this, [this, job, run = std::move(run), trace = std::move(trace)]() mutable {
                finishPreview(*job, std::move(run), std::move(trace));
            },
            Qt::QueuedConnection);
    });
}

void NodeEffectsController::finishPreview(const PreviewJob &job, application::NodeEffectRun run,
                                          application::NodeValueTrace trace)
{
    if (m_previewJob.get() == &job)
        m_previewJob.reset();
    const bool stale = job.generation != m_previewGeneration || job.progress.stop || m_applying || !m_shown;
    if (!stale) {
        const bool runFailed = !run.ran;
        const bool problemsChanged = m_runProblems != run.problems || m_runFailed != runFailed;
        m_runProblems = std::move(run.problems);
        m_runFailed = runFailed;
        if (run.ran && !hasRunErrors()) {
            m_trace = std::move(trace);
            m_previewSeconds = run.seconds;
            m_preview = std::move(run);
            m_previewKept = false;
        } else {
            m_previewKept = m_preview.has_value();
            if (!m_preview) {
                m_compareHeld = false;
                setComparingSource(false);
            }
        }
        emit previewChanged();
        if (problemsChanged) {
            emit graphChanged();
            emit changed();
        }
        emit inspectorChanged();
        emit videoChanged();
    }
    if (std::exchange(m_previewPending, false) && !m_applying && m_shown)
        runPreview();
}

void NodeEffectsController::edit(const NodeGraph &root)
{
    if (!m_editable || m_newerFormat)
        return;
    if (!m_pending) {
        const auto *s = session();
        m_pendingSession = s ? s->serial() : 0;
        m_pendingBase = graphLineText();
    }
    m_graph = root;
    m_pending = true;
    m_commitTimer.start();
    emit graphChanged();
    emit inspectorChanged();
    emit changed();
    schedulePreview();
}

void NodeEffectsController::editView(const NodeGraph &v)
{
    if (!m_graph)
        return;
    if (const auto root = application::withGraphAt(*m_graph, m_path, v))
        edit(*root);
}

void NodeEffectsController::commit()
{
    m_commitTimer.stop();
    if (!m_pending)
        return;
    const bool overwritten = pendingOverwritten();
    dropPending();
    auto *s = session();
    if (overwritten) {
        m_seenRevision = 0;
        refresh();
        return;
    }
    if (!s || !m_current || !m_graph)
        return;
    if (editKeepingTrust([&] { return application::editGraph(*s, *m_current, withChoice(*m_graph)).has_value(); })) {
        m_choices[*m_current].graphText = graphLineText();
        emit documentEdited();
    }
    m_seenRevision = 0;
    refresh();
}

QString NodeEffectsController::addNode(const QString &type, double x, double y, const QString &fromNode,
                                       const QString &fromPort)
{
    std::optional<NodeGraph> v = view();
    if (!v || !application::nodeSpec(utf8(type)))
        return {};
    const std::string id = application::freeNodeId(*v, utf8(type));
    GraphNode node{id, utf8(type)};
    node.at = std::pair(x, y);
    v->nodes.push_back(node);
    if (!fromNode.isEmpty())
        if (const auto ports = application::nodePorts(node))
            for (const application::PortSpec &p : ports->inputs) {
                const GraphWire wire{{utf8(fromNode), utf8(fromPort)}, {id, p.name}};
                if (!application::wireRefusal(*v, wire)) {
                    *v = application::withWire(std::move(*v), wire);
                    break;
                }
            }
    editView(*v);
    addRecent(type);
    setSelection({qstr(id)});
    return qstr(id);
}

void NodeEffectsController::moveNode(const QString &node, double x, double y)
{
    std::optional<NodeGraph> v = view();
    if (!v)
        return;
    for (GraphNode &n : v->nodes)
        if (n.id == utf8(node)) {
            if (n.at == std::pair(x, y))
                return;
            n.at = std::pair(x, y);
            editView(*v);
            return;
        }
}

void NodeEffectsController::removeNode(const QString &node)
{
    std::optional<NodeGraph> v = view();
    if (!v || !nodeOf(*v, utf8(node)))
        return;
    editView(application::withoutNode(std::move(*v), utf8(node)));
    if (m_selection.removeAll(node)) {
        emit selectionChanged();
        emit inspectorChanged();
    }
}

void NodeEffectsController::removeSelected()
{
    std::optional<NodeGraph> v = view();
    if (!v || m_selection.isEmpty())
        return;
    const int count = int(m_selection.size());
    for (const QString &id : std::as_const(m_selection))
        *v = application::withoutNode(std::move(*v), utf8(id));
    m_selection.clear();
    editView(*v);
    commit();
    emit selectionChanged();
    emit confirmed(QCoreApplication::translate("HikariSub.NodeEffects", "Deleted %n node(s)", "", count), true);
}

QString NodeEffectsController::wireProblem(const QString &fromNode, const QString &fromPort, const QString &toNode,
                                           const QString &toPort) const
{
    const std::optional<NodeGraph> v = view();
    if (!v)
        return QCoreApplication::translate("HikariSub.NodeEffects", "There is no graph to wire.");
    const auto refused = application::wireRefusal(*v, {{utf8(fromNode), utf8(fromPort)}, {utf8(toNode), utf8(toPort)}});
    if (!refused)
        return {};
    using application::WireRefusal;
    switch (refused->reason) {
    case WireRefusal::Types:
        return QCoreApplication::translate("HikariSub.NodeEffects", "A %1 can’t connect to a %2 input.").arg(portTypeTitle(refused->from), portTypeTitle(refused->to));
    case WireRefusal::Loop:
        return QCoreApplication::translate("HikariSub.NodeEffects", "That wire would make a loop.");
    case WireRefusal::SameNode:
        return QCoreApplication::translate("HikariSub.NodeEffects", "A node can’t take its own output.");
    case WireRefusal::UnknownNode:
    case WireRefusal::NotAnOutput:
    case WireRefusal::NotAnInput:
        break;
    }
    return QCoreApplication::translate("HikariSub.NodeEffects", "That port doesn’t exist.");
}

QString NodeEffectsController::connectPorts(const QString &fromNode, const QString &fromPort, const QString &toNode,
                                            const QString &toPort)
{
    const QString problem = wireProblem(fromNode, fromPort, toNode, toPort);
    if (problem.isEmpty())
        editView(application::withWire(*view(), {{utf8(fromNode), utf8(fromPort)}, {utf8(toNode), utf8(toPort)}}));
    return problem;
}

void NodeEffectsController::disconnectInput(const QString &node, const QString &port)
{
    std::optional<NodeGraph> v = view();
    if (!v)
        return;
    const std::size_t before = v->wires.size();
    std::erase_if(v->wires, [&](const GraphWire &w) { return w.to.node == utf8(node) && w.to.port == utf8(port); });
    if (v->wires.size() != before)
        editView(*v);
}

QStringList NodeEffectsController::nodeTypesTaking(const QString &portType) const
{
    QStringList out;
    const std::optional<application::PortType> from = application::portTypeNamed(utf8(portType));
    if (!from)
        return out;
    std::vector<application::NodeSpec> specs = application::nodeCatalogue();
    for (application::PluginNode &plugin : application::pluginNodes())
        specs.push_back(std::move(plugin.spec));
    for (const application::NodeSpec &spec : specs)
        if (std::ranges::any_of(spec.inputs, [&](const application::PortSpec &p) {
                return application::portTypesConnect(*from, p.type);
            }))
            out << qstr(spec.id);
    return out;
}

void NodeEffectsController::setField(const QString &node, const QString &field, const QVariant &value)
{
    std::optional<NodeGraph> v = view();
    if (!v)
        return;
    for (GraphNode &n : v->nodes) {
        if (n.id != utf8(node))
            continue;
        const application::NodeSpec *spec = application::nodeSpec(n.type);
        const application::FieldSpec *f = spec ? application::fieldSpec(*spec, utf8(field)) : nullptr;
        const Json j = fieldJson(f, value);
        if (const Json *had = n.fields.find(utf8(field)); had && had->dump() == j.dump())
            return;
        n.fields[utf8(field)] = j;
        editView(*v);
        return;
    }
}

bool NodeEffectsController::renameNode(const QString &from, const QString &to)
{
    const std::optional<NodeGraph> v = view();
    const auto renamed = v ? application::withNodeRenamed(*v, utf8(from), utf8(to)) : std::nullopt;
    if (!renamed)
        return false;
    editView(*renamed);
    m_selection.replaceInStrings(QRegularExpression(QStringLiteral("^%1$").arg(QRegularExpression::escape(from))), to);
    emit selectionChanged();
    emit inspectorChanged();
    return true;
}

bool NodeEffectsController::groupSelection()
{
    const std::optional<NodeGraph> v = view();
    if (!v || m_selection.isEmpty())
        return false;
    std::vector<std::string> ids;
    for (const QString &id : std::as_const(m_selection))
        ids.push_back(utf8(id));
    const std::string groupId = application::freeNodeId(*v, kGroup);
    const auto grouped = application::groupedNodes(*v, ids, groupId);
    if (!grouped)
        return false;
    editView(*grouped);
    setSelection({qstr(groupId)});
    return true;
}

bool NodeEffectsController::enterGroup(const QString &node)
{
    const std::optional<NodeGraph> v = view();
    const GraphNode *n = v ? nodeOf(*v, utf8(node)) : nullptr;
    if (!n || n->type != kGroup)
        return false;
    m_path.push_back(n->id);
    if (!view()) {
        m_path.pop_back();
        return false;
    }
    m_selection.clear();
    emit selectionChanged();
    emit graphChanged();
    emit inspectorChanged();
    return true;
}

bool NodeEffectsController::leaveGroup()
{
    if (m_path.empty())
        return false;
    const QString group = qstr(m_path.back());
    m_path.pop_back();
    emit graphChanged();
    setSelection({group});
    return true;
}

void NodeEffectsController::setSeed(qint64 seed)
{
    if (!m_graph || m_graph->seed == seed)
        return;
    NodeGraph root = *m_graph;
    root.seed = seed;
    edit(root);
}

void NodeEffectsController::newSeed()
{
    setSeed(QRandomGenerator::global()->bounded(1, 1000000));
}

void NodeEffectsController::setAllStyles(bool all)
{
    if (!m_graph || m_graph->allStyles == all)
        return;
    NodeGraph root = *m_graph;
    root.allStyles = all;
    edit(root);
    updateSources();
    emit changed();
}

bool NodeEffectsController::runGraphCommand(const std::function<bool(application::EditSession &)> &command)
{
    commit();
    auto *s = session();
    if (!s || !m_editable || !editKeepingTrust([&] { return command(*s); }))
        return false;
    emit documentEdited();
    m_seenRevision = 0;
    refresh();
    return true;
}

void NodeEffectsController::setStyle(const QString &style)
{
    if (!m_current || style == this->style())
        return;
    const core::LineId line = *m_current;
    runGraphCommand([&](application::EditSession &s) { return application::setGraphStyle(s, line, wide(style)).has_value(); });
}

namespace {

std::u8string defaultStyle(const core::Document &doc, const std::vector<core::LineId> &sources,
                           std::optional<core::LineId> source)
{
    for (const core::LineRecord *l : doc.lines())
        if ((source && l->id == *source) || (!source && application::isKaraokeLine(*l)))
            return l->style;
    (void)sources;
    for (const auto &section : doc.sections())
        for (const auto &record : section.records)
            if (const auto *style = std::get_if<core::StyleRecord>(&record); style && !style->fields.empty())
                return style->fields.front();
    return u8"Default";
}

}

bool NodeEffectsController::newGraph()
{
    const core::Document *doc = document();
    if (!doc)
        return false;
    NodeGraph graph;
    graph.nodes.push_back({"syl", "units.for_each"});
    graph.nodes.push_back({"emit", "output.emit"});
    graph.wires.push_back({{"syl", "units"}, {"emit", "units"}});
    graph = application::laidOutGraph(std::move(graph));
    const std::u8string name = application::freeGraphName(*doc, wide(QCoreApplication::translate("HikariSub.NodeEffects", "New graph")));
    const std::u8string style = defaultStyle(*doc, m_sources, m_source);
    std::optional<core::LineId> added;
    const bool done = runGraphCommand([&](application::EditSession &s) {
        const auto line = application::addGraph(s, name, style, graph);
        added = line ? std::optional(*line) : std::nullopt;
        return added.has_value();
    });
    if (done)
        setCurrent(added->value);
    return done;
}

bool NodeEffectsController::addPreset(int index)
{
    const core::Document *doc = document();
    const auto all = application::nodeGraphPresets();
    if (!doc || index < 0 || index >= int(all.size()))
        return false;
    const auto graph = application::parseGraph(all[std::size_t(index)].graph);
    if (!graph)
        return false;
    QString title;
    for (const QVariant &p : presets())
        if (p.toMap().value(QStringLiteral("index")).toInt() == index)
            title = p.toMap().value(QStringLiteral("title")).toString();
    const std::u8string name = application::freeGraphName(*doc, wide(title));
    const std::u8string style = defaultStyle(*doc, m_sources, m_source);
    std::optional<core::LineId> added;
    const bool done = runGraphCommand([&](application::EditSession &s) {
        const auto line = application::addGraph(s, name, style, application::laidOutGraph(*graph));
        added = line ? std::optional(*line) : std::nullopt;
        return added.has_value();
    });
    if (done)
        setCurrent(added->value);
    return done;
}

bool NodeEffectsController::addTypesettingGraph(int index)
{
    const core::Document *doc = document();
    const auto all = application::typesettingGraphs();
    if (!doc || index < 0 || index >= int(all.size()))
        return false;
    const auto graph = application::parseGraph(all[std::size_t(index)].graph);
    if (!graph)
        return false;
    QString title;
    for (const QVariant &p : typesettingPresets())
        if (p.toMap().value(QStringLiteral("index")).toInt() == index)
            title = p.toMap().value(QStringLiteral("title")).toString();
    const std::u8string name = application::freeGraphName(*doc, wide(title));
    const std::u8string style = defaultStyle(*doc, m_sources, m_sources.empty() ? m_source : std::optional(m_sources.front()));
    NodeGraph laidOut = application::laidOutGraph(*graph);
    for (const core::LineRecord *l : doc->lines())
        if (m_targets.contains(l->id) && application::isTypesettingSource(*l))
            laidOut.sources.push_back(application::lineRef(*l));
    std::optional<core::LineId> added;
    const bool done = runGraphCommand([&](application::EditSession &s) {
        const auto line = application::addGraph(s, name, style, laidOut);
        added = line ? std::optional(*line) : std::nullopt;
        return added.has_value();
    });
    if (done)
        setCurrent(added->value);
    return done;
}

bool NodeEffectsController::addFromPlugin(const QString &file)
{
    const auto graphs = application::pluginContent().graphs;
    const auto graph = std::ranges::find(graphs, std::filesystem::path(file.toStdU16String()),
                                         &application::PluginContentFile::file);
    if (graph == graphs.end())
        return false;
    std::ifstream in(graph->file, std::ios::binary);
    if (!in)
        return false;
    std::stringstream text;
    text << in.rdbuf();
    return addLibraryGraph(application::parseGraph(text.str()), graph->title);
}

bool NodeEffectsController::addLibraryGraph(const std::expected<application::NodeGraph, application::GraphProblem> &graph,
                                            std::u8string_view title)
{
    const core::Document *doc = document();
    if (!doc || !graph)
        return false;
    const std::u8string name = application::freeGraphName(*doc, title);
    const std::u8string style = defaultStyle(*doc, m_sources, m_source);
    std::optional<core::LineId> added;
    const bool done = runGraphCommand([&](application::EditSession &s) {
        const auto line = application::addGraph(s, name, style, application::laidOutGraph(*graph));
        added = line ? std::optional(*line) : std::nullopt;
        return added.has_value();
    });
    if (done)
        setCurrent(added->value);
    return done;
}

QString NodeEffectsController::graphNameProblem(const QString &name) const
{
    const std::u8string wanted = wide(name);
    if (!application::isGraphName(wanted))
        return QCoreApplication::translate("HikariSub.NodeEffects", "A graph name can’t be empty, start or end with a space, end with a dot, or hold “karaoke”, a "
                  "comma, a double quote, a control character or any of / \\ : * ? < > |.");
    if (std::ranges::any_of(m_graphs, [&](const application::DocumentGraph &g) { return g.name == wanted && g.line != m_current; }))
        return QCoreApplication::translate("HikariSub.NodeEffects", "Another graph in this file has that name.");
    return {};
}

bool NodeEffectsController::renameGraph(const QString &name)
{
    if (!m_current || !graphNameProblem(name).isEmpty())
        return false;
    const core::LineId line = *m_current;
    return runGraphCommand([&](application::EditSession &s) { return application::renameGraph(s, line, wide(name)).has_value(); });
}

bool NodeEffectsController::duplicateGraph()
{
    commit();
    const core::Document *doc = document();
    const application::DocumentGraph *g = currentGraph();
    if (!doc || !g || !m_graph)
        return false;
    const std::u8string name = application::freeGraphName(*doc, wide(QCoreApplication::translate("HikariSub.NodeEffects", "%1 copy").arg(qstr(g->name))));
    const std::u8string style = g->style;
    const NodeGraph graph = *m_graph;
    std::optional<core::LineId> added;
    const bool done = runGraphCommand([&](application::EditSession &s) {
        const auto line = application::addGraph(s, name, style, graph, "Duplicate graph");
        added = line ? std::optional(*line) : std::nullopt;
        return added.has_value();
    });
    if (done)
        setCurrent(added->value);
    return done;
}

namespace {
constexpr std::string_view kExportFormat = "nodeEffects.exportFormat";
}

void NodeEffectsController::setSettings(application::Settings *settings)
{
    m_settings = settings;
    emit exportFormatChanged();
}

bool NodeEffectsController::exportKaraOK() const
{
    return !m_settings || m_settings->text(kExportFormat) != "stock";
}

void NodeEffectsController::dismissExportNotice()
{
    if (m_exportNotice.isEmpty())
        return;
    m_exportNotice.clear();
    emit exportNoticeChanged();
}

QVariantList NodeEffectsController::exportAsTemplate(bool karaOK)
{
    if (!m_current)
        return {};
    if (m_settings && karaOK != exportKaraOK()) {
        m_settings->set(kExportFormat, std::string(karaOK ? "karaOK" : "stock"));
        emit exportFormatChanged();
    }
    const core::LineId line = *m_current;
    const auto format = karaOK ? application::TemplateFormat::KaraOK : application::TemplateFormat::Stock;
    const bool trust = trusted();
    std::vector<application::NodeEffectProblem> blockers;
    std::optional<application::TemplateExportResult> result;
    runGraphCommand([&](application::EditSession &s) {
        auto exported = application::exportTemplateLines(s, line, format, trust);
        if (!exported) {
            blockers = std::move(exported.error());
            return false;
        }
        result = *exported;
        return true;
    });
    const QString notice =
        result && result->hasBuild
            ? //: Shown in the Node effects mode bar after exporting a graph containing a Build node; %n is the number of template lines added
              QCoreApplication::translate(
                  "HikariSub.NodeEffects",
                  "Exported %n template line(s). Text is measured with HikariSub’s fonts; in Aegisub, pieces may sit slightly differently.",
                  "", result->lines)
            : QString();
    if (m_exportNotice != notice) {
        m_exportNotice = notice;
        emit exportNoticeChanged();
    }
    QVariantList out;
    for (const application::NodeEffectProblem &p : blockers)
        out << problemRow(p.node, {}, p.message, QStringLiteral("error"));
    return out;
}

bool NodeEffectsController::deleteGraph()
{
    if (!m_current)
        return false;
    const core::LineId line = *m_current;
    const QString name = this->name();
    const core::Document *doc = document();
    const auto lines = doc ? std::ranges::count_if(doc->lines(), [&](const core::LineRecord *l) {
        return application::isGeneratedBy(*l, wide(name));
    }) : 0;
    dropPending();
    if (!runGraphCommand([&](application::EditSession &s) { return application::deleteGraph(s, line).has_value(); }))
        return false;
    dismissExportNotice();
    emit confirmed(lines == 0 ? QCoreApplication::translate("HikariSub.NodeEffects", "Deleted “%1”").arg(name)
                              : QCoreApplication::translate("HikariSub.NodeEffects", "Deleted “%1” and its %n line(s)", "",
                                                            int(lines)).arg(name),
                   true);
    return true;
}

bool NodeEffectsController::apply(bool selectedOnly)
{
    commit();
    if (!(selectedOnly ? canApplySelected() : canApply()))
        return false;
    return applyOn(selectedOnly ? m_sourceSelection : std::set<core::LineId>(m_sources.begin(), m_sources.end()));
}

}
