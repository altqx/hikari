#include "node_effects_controller.h"

#include "hikari/application/node_effects.h"
#include "hikari/application/template_preview.h"

#include <algorithm>

namespace hikari::ui {

using application::NodeGraph;

std::vector<const core::LineRecord *> NodeEffectsController::candidateLines() const
{
    std::vector<const core::LineRecord *> out;
    const core::Document *doc = document();
    const application::DocumentGraph *g = currentGraph();
    if (!doc || !g)
        return out;
    for (const core::LineRecord *l : doc->lines())
        if (typesetting() ? application::isTypesettingSource(*l)
                          : application::isKaraokeLine(*l) && ((m_graph && m_graph->allStyles) || l->style == g->style))
            out.push_back(l);
    return out;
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
    const std::vector<const core::LineRecord *> candidates = candidateLines();
    const auto &refs = typesetting() ? m_graph->sources : m_graph->skip;
    const application::ResolvedLineRefs found = application::resolveLineRefs(candidates, refs);
    c.lines.insert(found.lines.begin(), found.lines.end());
    c.missing = found.missing;
    if (!typesetting())
        return c;
    if (refs.empty()) {
        std::optional<core::LineId> last;
        for (const core::LineRecord *l : document()->lines()) {
            if (application::isGeneratedBy(*l, g->name)) {
                if (const auto owner = l->generatedFrom.value != 0 ? std::optional(l->generatedFrom) : last)
                    c.lines.insert(*owner);
                continue;
            }
            last = application::isTypesettingSource(*l) ? std::optional(l->id) : std::nullopt;
        }
    }
    for (const core::LineRecord *l : candidates)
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

bool NodeEffectsController::canRun() const
{
    return m_editable && m_graph && !m_newerFormat && trusted() && application::validateGraph(*m_graph).empty();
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
    if (!s || !g || !m_graph || lines.empty())
        return false;
    application::NodeEffectOptions o = options();
    std::optional<application::NodeEffectRun> owners;
    const bool everyLine = !typesetting() && lines.size() == m_candidates.size();
    if (!typesetting() && !everyLine)
        owners = application::runNodeEffect(s->document(), g->name, g->style, *m_graph, o);
    if (!everyLine)
        o.sources = lines;
    const application::NodeEffectRun run = application::runNodeEffect(s->document(), g->name, g->style, *m_graph, o);
    if (!run.ran || !run.ok()) {
        m_lastApply = {{QStringLiteral("failed"), true}};
        emit changed();
        return false;
    }
    if (!application::applyNodeEffect(*s, run, owners ? &*owners : nullptr))
        return false;
    m_lastApply = {{QStringLiteral("lines"), qulonglong(run.lines.size())},
                   {QStringLiteral("sources"), qulonglong(run.applied.size())},
                   {QStringLiteral("ms"), run.seconds * 1000}};
    emit documentEdited();
    m_seenRevision = 0;
    refresh();
    return true;
}

}
