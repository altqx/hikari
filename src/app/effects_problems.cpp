#include "hikari/app/effects_problems.h"

#include "hikari/application/node_graph.h"

#include <QCoreApplication>
#include <QRegularExpression>
#include <QString>
#include <QStringList>

#include <algorithm>

namespace hikari::app {

namespace {

using application::Problem;
using application::ProblemSeverity;

QString qs(const std::u8string &text)
{
    return QString::fromUtf8(reinterpret_cast<const char *>(text.data()), qsizetype(text.size()));
}

std::optional<std::pair<std::size_t, std::size_t>> idRange(const QString &text, const std::string &path)
{
    qsizetype from = 0;
    QRegularExpressionMatch found;
    for (const QString &id : QString::fromStdString(path).split(QLatin1Char('/'))) {
        const QRegularExpression pattern(QStringLiteral(R"re("id"\s*:\s*"(%1)")re").arg(QRegularExpression::escape(id)));
        found = pattern.match(text, from);
        if (!found.hasMatch())
            return std::nullopt;
        from = found.capturedEnd();
    }
    return std::pair{std::size_t(found.capturedStart(1)), std::size_t(found.capturedEnd(1))};
}

QString passesText(const application::GraphNode &node)
{
    QStringList inputs;
    for (const application::BypassPass &pass : application::bypassPasses(node))
        if (pass.input && !inputs.contains(QString::fromStdString(*pass.input)))
            inputs << QString::fromStdString(*pass.input);
    const QString id = QString::fromStdString(node.id);
    if (inputs.isEmpty())
        return QCoreApplication::translate("HikariSub.NodeEffects", "“%1” bypassed: passes nothing through").arg(id);
    return QCoreApplication::translate("HikariSub.NodeEffects", "“%1” bypassed: passes %2 through")
        .arg(id, inputs.join(QStringLiteral(", ")));
}

}

std::vector<Problem> graphLineProblems(const core::LineRecord &line)
{
    std::vector<Problem> out;
    if (!application::graphNameOf(line))
        return out;
    const auto graph = application::parseGraph(std::string(line.text.begin(), line.text.end()));
    if (!graph)
        return out;
    const QString text = qs(line.text);
    for (const application::GraphNode &node : application::bypassedNodes(*graph)) {
        Problem problem;
        problem.line = line.id;
        problem.severity = ProblemSeverity::Info;
        problem.code = "bypassed";
        problem.message = passesText(node).toStdString();
        problem.against = line.text;
        if (const auto range = idRange(text, node.id)) {
            problem.from = range->first;
            problem.to = range->second;
        }
        out.push_back(std::move(problem));
    }
    return out;
}

void EffectsProblems::sync(const std::vector<std::pair<application::DocumentId, const application::EditSession *>> &open)
{
    std::erase_if(m_seen, [&](const auto &entry) {
        return std::ranges::none_of(open, [&](const auto &o) { return o.first.value == entry.first; });
    });
    for (const auto &[id, session] : open) {
        if (!session)
            continue;
        Seen &seen = m_seen[id.value];
        if (seen.revision == session->revision())
            continue;
        seen.revision = session->revision();
        std::map<std::uint64_t, Seen::Line> lines;
        std::vector<Problem> problems;
        for (const core::LineRecord *line : session->document().lines()) {
            if (!application::graphNameOf(*line))
                continue;
            const auto known = seen.lines.find(line->id.value);
            Seen::Line &entry = lines[line->id.value];
            if (known != seen.lines.end() && known->second.text == line->text)
                entry = std::move(known->second);
            else
                entry = {line->text, graphLineProblems(*line)};
            problems.insert(problems.end(), entry.problems.begin(), entry.problems.end());
        }
        seen.lines = std::move(lines);
        if (problems.size() > application::Problems::kMostPerDocument)
            problems.resize(application::Problems::kMostPerDocument);
        if (problems == seen.problems)
            continue;
        seen.problems = problems;
        m_problems.set("hikari", std::string(kSource),
                       QCoreApplication::translate("HikariSub.NodeEffects", "Node effects").toStdString(), id, "default",
                       std::move(problems));
    }
}

}
