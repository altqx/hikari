#include "node_effects_controller.h"

#include "hikari/application/node_effects.h"
#include "hikari/application/template_preview.h"

#include <algorithm>
#include <utility>

namespace hikari::ui {

using application::NodeGraph;

std::vector<const core::LineRecord *> NodeEffectsController::candidateLines() const
{
    const core::Document *doc = document();
    const application::DocumentGraph *g = currentGraph();
    if (!doc || !g)
        return {};
    return application::graphCandidates(*doc, g->style, m_graph ? *m_graph : NodeGraph{});
}

const NodeEffectsController::Choice &NodeEffectsController::resolvedChoice()
{
    const application::DocumentGraph *g = currentGraph();
    Choice &c = m_choices[g->line];
    const std::optional<std::u8string> text = graphLineText();
    if (c.graphText && c.graphText == text)
        return c;
    c = {.graphText = text};
    if (!m_graph)
        return c;
    application::GraphChoice stored = application::storedChoice(*document(), g->name, g->style, *m_graph);
    c.lines = std::move(stored.lines);
    c.missing = stored.missing;
    if (!typesetting())
        return c;
    for (const core::LineRecord *l : candidateLines())
        if (m_targets.contains(l->id))
            c.lines.insert(l->id);
    m_targets.clear();
    return c;
}

void NodeEffectsController::changeChoice(const std::function<void(std::set<core::LineId> &)> &change)
{
    if (!m_graph || !m_current || !m_editable || m_newerFormat)
        return;
    std::set<core::LineId> chosen(m_sources.begin(), m_sources.end());
    change(chosen);
    Choice &c = m_choices[*m_current];
    c.missing = 0;
    c.lines.clear();
    for (const core::LineId id : m_candidates)
        if (chosen.contains(id) == typesetting())
            c.lines.insert(id);
    updateSources();
    const auto isSource = [&](std::optional<core::LineId> id) { return id && std::ranges::find(m_sources, *id) != m_sources.end(); };
    if (!m_sources.empty() && !isSource(m_source))
        m_source = isSource(activeSource()) ? activeSource() : std::optional(m_sources.front());
    edit(*m_graph);
}

NodeGraph NodeEffectsController::withChoice(NodeGraph graph) const
{
    const auto c = m_current ? m_choices.find(*m_current) : m_choices.end();
    if (c == m_choices.end())
        return graph;
    graph.sources.clear();
    graph.skip.clear();
    auto &refs = graph.target == application::GraphTarget::Lines ? graph.sources : graph.skip;
    for (const core::LineRecord *l : candidateLines())
        if (c->second.lines.contains(l->id))
            refs.push_back(application::lineRef(*l));
    return graph;
}

int NodeEffectsController::chosenNotFound() const
{
    const auto c = m_current ? m_choices.find(*m_current) : m_choices.end();
    return c == m_choices.end() ? 0 : int(c->second.missing);
}

bool NodeEffectsController::canUseGridSelection() const
{
    return std::ranges::any_of(m_gridSelection, [&](core::LineId id) {
        return std::ranges::find(m_candidates, id) != m_candidates.end() &&
               std::ranges::find(m_sources, id) == m_sources.end();
    });
}

void NodeEffectsController::setChosen(const QVariantList &lines, bool chosen)
{
    changeChoice([&](std::set<core::LineId> &set) {
        for (const QVariant &v : lines)
            if (chosen)
                set.insert(core::LineId{v.toULongLong()});
            else
                set.erase(core::LineId{v.toULongLong()});
    });
}

void NodeEffectsController::chooseStyle(const QString &style)
{
    const QByteArray name = style.toUtf8();
    const std::u8string wanted(name.begin(), name.end());
    changeChoice([&](std::set<core::LineId> &set) {
        for (const core::LineRecord *l : candidateLines())
            if (wanted.empty() || l->style == wanted)
                set.insert(l->id);
    });
}

void NodeEffectsController::clearChosen()
{
    changeChoice([](std::set<core::LineId> &set) { set.clear(); });
}

void NodeEffectsController::useGridSelection()
{
    changeChoice([&](std::set<core::LineId> &set) { set.insert(m_gridSelection.begin(), m_gridSelection.end()); });
}

bool NodeEffectsController::hasRunErrors() const
{
    return m_runFailed || std::ranges::any_of(m_runProblems, [](const application::NodeEffectProblem &p) {
               return p.severity == application::ProblemSeverity::Error;
           });
}

bool NodeEffectsController::canRun() const
{
    return m_editable && m_graph && !m_newerFormat && trusted() && application::validateGraph(*m_graph).empty()
           && !hasRunErrors();
}

bool NodeEffectsController::applyToEvery()
{
    commit();
    return !typesetting() && canRun() && applyOn(std::set<core::LineId>(m_candidates.begin(), m_candidates.end()));
}

bool NodeEffectsController::applyAt(int ms)
{
    commit();
    if (!canRun())
        return false;
    const core::DocumentTime at(qint64(ms) * 1000);
    std::optional<core::LineId> line;
    for (const core::LineRecord *l : candidateLines())
        if (l->start.value <= at && at < l->end.value &&
            (!line || (std::ranges::find(m_sources, l->id) != m_sources.end() &&
                       std::ranges::find(m_sources, *line) == m_sources.end())))
            line = l->id;
    return line && applyOn({*line});
}

bool NodeEffectsController::applyOn(const std::set<core::LineId> &lines)
{
    const application::DocumentGraph *g = currentGraph();
    auto *s = session();
    if (!s || !g || !m_graph || lines.empty() || m_applying)
        return false;
    auto job = std::make_shared<ApplyJob>();
    job->session = s->serial();
    job->revision = s->revision();
    job->lines = lines;
    m_applying = job;
    stopPreview();
    m_applyThread = std::jthread([this, job, document = s->document(), name = g->name, style = g->style,
                                  graph = *m_graph, o = options(), lines, typesetting = typesetting(),
                                  everyLine = !typesetting() && lines.size() == m_candidates.size()]() mutable {
        std::optional<application::NodeEffectRun> owners;
        if (!typesetting && !everyLine) {
            o.progress = &job->owners;
            owners = application::runNodeEffect(document, name, style, graph, o);
        }
        if (!everyLine)
            o.sources = lines;
        o.progress = &job->run;
        application::NodeEffectRun run = application::runNodeEffect(document, name, style, graph, o);
        QMetaObject::invokeMethod(
            this, [this, job, run = std::move(run), owners = std::move(owners)]() mutable {
                finishApply(*job, std::move(run), std::move(owners));
            },
            Qt::QueuedConnection);
    });
    m_applyingTick.start();
    emit applyingChanged();
    emit changed();
    return true;
}

void NodeEffectsController::finishApply(const ApplyJob &job, application::NodeEffectRun run,
                                        std::optional<application::NodeEffectRun> owners)
{
    m_applying.reset();
    m_applyingTick.stop();
    auto *s = session();
    bool edited = false;
    if (job.run.stop || job.owners.stop) {
        m_lastApply = {};
    } else if (!s || s->serial() != job.session || s->revision() != job.revision) {
        m_lastApply = {{QStringLiteral("failed"), true}, {QStringLiteral("changedMeanwhile"), true}};
        m_droppedApply = job.lines;
    } else if (!run.ran || run.hasErrors()) {
        m_lastApply = {{QStringLiteral("failed"), true}};
    } else if (application::applyNodeEffect(*s, run, owners ? &*owners : nullptr)) {
        m_lastApply = {{QStringLiteral("lines"), qulonglong(run.lines.size())},
                       {QStringLiteral("sources"), qulonglong(run.applied.size())},
                       {QStringLiteral("ms"), run.seconds * 1000}};
        edited = true;
    }
    emit applyingChanged();
    if (edited) {
        emit documentEdited();
        m_seenRevision = 0;
        refresh();
    }
    emit changed();
    schedulePreview();
}

QVariantMap NodeEffectsController::applying() const
{
    if (!m_applying)
        return {};
    return {{QStringLiteral("done"), qulonglong(m_applying->run.done)},
            {QStringLiteral("total"), qulonglong(m_applying->run.total)}};
}

bool NodeEffectsController::applyAgain()
{
    commit();
    if (!m_lastApply.value(QStringLiteral("changedMeanwhile")).toBool() || !canRun())
        return false;
    return applyOn(std::exchange(m_droppedApply, {}));
}

void NodeEffectsController::stopApplying()
{
    if (!m_applying)
        return;
    m_applying->run.stop = true;
    m_applying->owners.stop = true;
}

}
