#include "hikari/app/inline_ai_controller.h"

#include "hikari/api/api.h"
#include "hikari/app/agent_controller.h"
#include "hikari/app/ai_features.h"
#include "hikari/app/review_controller.h"
#include "diff_html.h"
#include "hikari/application/ai_review.h"
#include "hikari/application/document_files.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/workspace.h"
#include "hikari/backends/ai_agent.h"
#include "hikari/application/grid_clipboard.h"
#include "hikari/backends/ai_inline_run.h"
#include "hikari/backends/ai_requests.h"
#include "hikari/backends/ai_translation_run.h"
#include "line_measures.h"
#include "settings_store.h"

#include <absl/container/flat_hash_map.h>
#include <absl/container/flat_hash_set.h>

#include <QCoreApplication>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPointer>

#include <algorithm>
#include <limits>
#include <map>
#include <set>

namespace hikari::app {

namespace ai = hikari::application::ai;
namespace in = hikari::application::ai_inline;
using api::Json;
using backends::ai::InlineRun;
using backends::ai::TranslationRun;

namespace {

constexpr int kParallel = 4;
constexpr int kRecentKept = 5;
constexpr std::size_t kBeforeKept = 5;
// The translator, the reviewer and the coherence sweep each see every Line once when nothing is retried.
constexpr double kPipelinePasses = 3;

QString qs(std::u8string_view s)
{
    return QString::fromUtf8(reinterpret_cast<const char *>(s.data()), static_cast<qsizetype>(s.size()));
}

std::string str(std::u8string_view s)
{
    return {reinterpret_cast<const char *>(s.data()), s.size()};
}

std::optional<ai::Role> roleFromId(const QString &id)
{
    if (id == QLatin1String("chat"))
        return ai::Role::Chat;
    if (id == QLatin1String("translator"))
        return ai::Role::Translator;
    if (id == QLatin1String("reviewer"))
        return ai::Role::Reviewer;
    return std::nullopt;
}

QString inlineRoleId(ai::Role role)
{
    switch (role) {
    case ai::Role::Translator: return QStringLiteral("translator");
    case ai::Role::Reviewer: return QStringLiteral("reviewer");
    default: return QStringLiteral("chat");
    }
}

QVariantMap parsed(const QString &json)
{
    return QJsonDocument::fromJson(json.toUtf8()).object().toVariantMap();
}

in::Neighbours neighboursOf(const std::vector<const core::LineRecord *> &lines, std::size_t row, int count)
{
    in::Neighbours out;
    if (count <= 0 || row >= lines.size())
        return out;
    for (std::size_t i = row; i-- > 0 && static_cast<int>(out.before.size()) < count;)
        if (!lines[i]->comment)
            if (std::u8string text = in::stripped(lines[i]->text); !text.empty())
                out.before.insert(out.before.begin(), std::move(text));
    for (std::size_t i = row + 1; i < lines.size() && static_cast<int>(out.after.size()) < count; ++i)
        if (!lines[i]->comment)
            if (std::u8string text = in::stripped(lines[i]->text); !text.empty())
                out.after.push_back(std::move(text));
    return out;
}

std::optional<std::pair<qsizetype, qsizetype>> wordToReplace(const QString &text, qsizetype start, qsizetype end)
{
    if (start < 0 || end < start || end > text.size())
        return std::nullopt;
    const auto escaped = [&](qsizetype i) { return i > 0 && text[i - 1] == u'\\'; };
    const auto letter = [&](qsizetype i) { return (text[i].isLetterOrNumber() || text[i].isMark()) && !escaped(i); };
    const auto inWord = [&](qsizetype i) {
        if (letter(i))
            return true;
        const QChar c = text[i];
        return (c == u'\'' || c == u'\u2019' || c == u'-') && i > 0 && i + 1 < text.size() && letter(i - 1) &&
               letter(i + 1);
    };
    if (start == end) {
        while (start > 0 && inWord(start - 1))
            --start;
        while (end < text.size() && inWord(end))
            ++end;
    } else if ((start > 0 && inWord(start - 1)) || (end < text.size() && inWord(end))) {
        return std::nullopt;
    }
    if (start == end)
        return std::nullopt;
    for (qsizetype i = start; i < end; ++i)
        if (!inWord(i))
            return std::nullopt;
    const qsizetype open = text.lastIndexOf(u'{', start);
    if (open >= 0) {
        const qsizetype close = text.indexOf(u'}', open);
        if (close < 0 || close >= start)
            return std::nullopt;
    }
    return std::pair{start, end};
}

}

enum class LineState { Waiting, Changed, Same, DroppedTag, Empty, Failed, Edited, Written, Dropped };

struct InlineAiController::Synonyms {
    SynonymTarget target;
    std::u8string lineTextWhenAsked;
    QString word;
    QString state;
    QStringList words;
    QString error;
    ai::StreamId stream = 0;
};

struct InlineAiController::Line {
    std::uint64_t key = 0;
    core::LineId id;
    std::u8string before; // the Line's whole text when it was sent
    std::u8string after;
    LineState state = LineState::Waiting;
    QString error;
    // What the written field held: the Translated text in Translation mode, else `before`.
    std::u8string previous;
    bool needsReview = false;
    QStringList issues;
};

struct InlineAiController::Run {
    application::DocumentId document;
    QVariantMap ask;
    in::Ask parsed;
    ai::Role role = ai::Role::Chat;
    std::string label; // the action as the review and History name it
    std::string mode;
    std::optional<std::pair<std::size_t, std::size_t>> span;
    std::vector<Line> lines;
    absl::flat_hash_map<std::uint64_t, std::size_t> indexByKey;
    std::int64_t lastRevision = -1;
    std::size_t skipped = 0;
    std::unique_ptr<backends::ai::LineRun> engine;
    // Translate in Translation mode writes the Translated text and marks Lines that still need review Unconfirmed.
    bool translationMode = false;
    std::vector<TranslationRun::ProjectFile> projectFiles;
    std::size_t pipelineDone = 0;
    bool modelsWaitForTrust = false;
    QString end;
    double cost = 0;
    bool costKnown = true;
    bool dismissed = false;
};

InlineAiController::InlineAiController(Wiring wiring, QObject *parent) : QObject(parent), m_wiring(std::move(wiring))
{
    connect(&m_wiring.ai, &AiFeatures::switched, this, [this] {
        if (!on())
            m_run.reset();
        emit changed();
        emit runChanged();
    });
    connect(&m_wiring.settings, &ui::SettingsStore::changed, this, [this](const QString &id) {
        if (id.startsWith(QLatin1String("ai.")))
            emit changed();
        else if (id.startsWith(QLatin1String("grid.")))
            updateMaxCps();
    });
    connect(&m_wiring.agent, &AgentController::modelsChanged, this, &InlineAiController::changed);
    updateMaxCps();
}

InlineAiController::~InlineAiController() = default;

bool InlineAiController::on() const
{
    return m_wiring.ai.on();
}

QVariantMap InlineAiController::ready() const
{
    const ai::Providers *providers = on() ? m_wiring.ai.providers() : nullptr;
    QVariantMap out;
    bool any = false;
    for (const ai::Role role : {ai::Role::Chat, ai::Role::Translator, ai::Role::Reviewer}) {
        const bool served = providers && providers->config().modelFor(role).has_value();
        out[inlineRoleId(role)] = served;
        any = any || served;
    }
    out[QStringLiteral("any")] = any;
    return out;
}

QVariantList InlineAiController::actions() const
{
    QVariantList out;
    for (const QString &row : m_wiring.settings.list(kActionsSetting)) {
        QVariantMap a = parsed(row);
        if (a.value(QStringLiteral("name")).toString().trimmed().isEmpty())
            continue;
        if (!roleFromId(a.value(QStringLiteral("role")).toString()))
            a[QStringLiteral("role")] = QStringLiteral("chat");
        out.push_back(a);
    }
    return out;
}

void InlineAiController::setActions(const QVariantList &list)
{
    QStringList rows;
    for (const QVariant &v : list) {
        const QVariantMap a = v.toMap();
        const QString name = a.value(QStringLiteral("name")).toString().trimmed();
        if (name.isEmpty())
            continue;
        QJsonObject o;
        o[QStringLiteral("name")] = name;
        o[QStringLiteral("instruction")] = a.value(QStringLiteral("instruction")).toString().trimmed();
        o[QStringLiteral("role")] = inlineRoleId(roleFromId(a.value(QStringLiteral("role")).toString()).value_or(ai::Role::Chat));
        o[QStringLiteral("ask")] = a.value(QStringLiteral("ask")).toBool();
        rows.push_back(QString::fromUtf8(QJsonDocument(o).toJson(QJsonDocument::Compact)));
    }
    m_wiring.settings.set(kActionsSetting, rows);
}

QString InlineAiController::translateTo() const
{
    if (m_wiring.targetLanguage)
        if (const QString project = m_wiring.targetLanguage().trimmed(); !project.isEmpty())
            return project;
    const QString language = m_wiring.settings.text(kTranslateToSetting).trimmed();
    return language.isEmpty() ? QStringLiteral("English") : language;
}

void InlineAiController::projectChanged()
{
    emit changed();
}

QStringList InlineAiController::recentInstructions() const
{
    return m_wiring.settings.list(kRecentSetting).mid(0, kRecentKept);
}

QVariantMap InlineAiController::last() const
{
    return m_lastAsk;
}

void InlineAiController::updateMaxCps()
{
    const auto profile = application::profileReadingLimits(m_wiring.settings.settings());
    const auto target = m_wiring.workspace.editingTarget();
    const core::Document *doc = target ? documentOf(*target) : nullptr;
    const int cps = (doc ? application::readingLimits(*doc, profile) : profile).cpsWarning;
    if (cps == m_maxCps)
        return;
    m_maxCps = cps;
    emit maxCpsChanged();
}

std::string InlineAiController::mode() const
{
    const std::string m = m_wiring.settings.text(AgentController::kModeSetting).toStdString();
    return m == "manual" || m == "full" ? m : std::string("auto");
}

const core::Document *InlineAiController::documentOf(application::DocumentId document) const
{
    application::EditSession *session = m_wiring.files.session(document);
    return session ? &session->document() : nullptr;
}

std::optional<in::Ask> InlineAiController::askOf(const QVariantMap &map, std::string *label, ai::Role *role) const
{
    const auto action = in::actionFromId(map.value(QStringLiteral("action")).toString().toStdString());
    if (!action)
        return std::nullopt;
    in::Ask ask;
    ask.action = *action;
    ask.maxCps = m_maxCps;
    ai::Role r = ai::Role::Chat;
    QString name;
    switch (*action) {
    case in::Action::Rewrite:
        ask.instruction = map.value(QStringLiteral("instruction")).toString().trimmed().toStdString();
        if (ask.instruction.empty())
            return std::nullopt;
        name = QCoreApplication::translate("HikariSub.InlineAi", "Rewrite");
        break;
    case in::Action::Shorten:
        name = QCoreApplication::translate("HikariSub.InlineAi", "Shorten");
        break;
    case in::Action::Spelling:
        r = ai::Role::Reviewer;
        name = QCoreApplication::translate("HikariSub.InlineAi", "Fix spelling");
        break;
    case in::Action::Translate: {
        r = ai::Role::Translator;
        const QString language = map.value(QStringLiteral("language")).toString().trimmed();
        ask.language = (language.isEmpty() ? translateTo() : language).toStdString();
        name = QCoreApplication::translate("HikariSub.InlineAi", "Translate");
        break;
    }
    case in::Action::Custom: {
        const QVariantList all = actions();
        const int index = map.value(QStringLiteral("custom"), -1).toInt();
        if (index < 0 || index >= all.size())
            return std::nullopt;
        const QVariantMap custom = all[index].toMap();
        const QString typed = map.value(QStringLiteral("instruction")).toString().trimmed();
        ask.instruction = (typed.isEmpty() ? custom.value(QStringLiteral("instruction")).toString() : typed).toStdString();
        if (ask.instruction.empty())
            return std::nullopt;
        r = roleFromId(custom.value(QStringLiteral("role")).toString()).value_or(ai::Role::Chat);
        name = custom.value(QStringLiteral("name")).toString();
        break;
    }
    }
    if (label)
        *label = name.toStdString();
    if (role)
        *role = r;
    return ask;
}

std::optional<InlineAiController::Picked> InlineAiController::pick(const in::Ask &ask, bool editor) const
{
    const auto target = m_wiring.workspace.editingTarget();
    application::EditSession *session = target ? m_wiring.files.session(*target) : nullptr;
    if (!session)
        return std::nullopt;
    const application::Selection &selection = session->selection();
    std::vector<core::LineId> lines;
    if (editor || selection.selected.empty()) {
        if (selection.active)
            lines.push_back(*selection.active);
    } else {
        lines.assign(selection.selected.begin(), selection.selected.end());
    }
    return pick(ask, *target, std::move(lines));
}

std::optional<InlineAiController::Picked> InlineAiController::pick(const in::Ask &ask, application::DocumentId document,
                                                                   std::vector<core::LineId> lines) const
{
    const core::Document *doc = documentOf(document);
    if (!doc)
        return std::nullopt;
    std::ranges::sort(lines, {}, [doc](core::LineId id) {
        return doc->row(id).value_or(std::numeric_limits<std::size_t>::max());
    });
    Picked out{document, {}, 0};
    ui::MeasureOptions measure;
    measure.allCharsForCps = m_wiring.settings.boolean("grid.calcSpacesAndPunctuationForCps");
    for (const core::LineId id : lines) {
        const core::LineRecord *line = doc->line(id);
        if (!line)
            continue;
        if (in::skipOf(*line) != in::Skip::None) {
            ++out.skipped;
            continue;
        }
        if (ask.action == in::Action::Shorten) {
            const ui::LineMeasures m = ui::measureLine(qs(line->text), doc->format(), measure);
            if (ui::legacyCps(m.chars, line->start.value.microseconds() / 1000, line->end.value.microseconds() / 1000) <=
                ask.maxCps)
                continue;
        }
        out.send.push_back(id);
    }
    return out;
}

QVariantMap InlineAiController::plan(const QVariantMap &askMap, bool editor) const
{
    QVariantMap out;
    ai::Role role = ai::Role::Chat;
    QVariantMap probe = askMap;
    if (probe.value(QStringLiteral("action")).toString() == QLatin1String("rewrite") &&
        probe.value(QStringLiteral("instruction")).toString().trimmed().isEmpty())
        probe[QStringLiteral("instruction")] = QStringLiteral("-");
    if (probe.value(QStringLiteral("action")).toString() == QLatin1String("custom") &&
        probe.value(QStringLiteral("instruction")).toString().trimmed().isEmpty())
        probe[QStringLiteral("instruction")] = QStringLiteral("-");
    const auto ask = askOf(probe, nullptr, &role);
    const auto picked = ask ? pick(*ask, editor) : std::nullopt;
    const ai::Providers *providers = m_wiring.ai.providers();
    const auto model = providers ? providers->config().modelFor(role) : std::nullopt;
    out[QStringLiteral("role")] = inlineRoleId(role);
    out[QStringLiteral("ready")] = model.has_value();
    out[QStringLiteral("send")] = picked ? static_cast<int>(picked->send.size()) : 0;
    out[QStringLiteral("skipped")] = picked ? static_cast<int>(picked->skipped) : 0;
    out[QStringLiteral("confirm")] = picked && static_cast<int>(picked->send.size()) > kConfirmOver;
    out[QStringLiteral("model")] = QString();
    out[QStringLiteral("provider")] = QString();
    double estimate = -1;
    if (model && providers) {
        out[QStringLiteral("model")] = QString::fromStdString(model->modelId);
        if (const ai::Provider *p = providers->config().provider(model->providerId))
            out[QStringLiteral("provider")] = QString::fromStdString(p->name);
        const auto price = backends::ai::priceOf(&providers->config(), *model);
        const core::Document *doc = picked ? documentOf(picked->document) : nullptr;
        if (price && doc && ask) {
            estimate = 0;
            const int context = static_cast<int>(m_wiring.settings.integer(kContextLinesSetting));
            const auto allLines = context > 0 ? doc->lines() : std::vector<const core::LineRecord *>{};
            for (const core::LineId id : picked->send) {
                const core::LineRecord *line = doc->line(id);
                if (!line)
                    continue;
                const std::size_t row = doc->row(id).value_or(allLines.size());
                const in::Prepared p = in::prepare(*ask, *line, neighboursOf(allLines, row, context));
                const double input = static_cast<double>(p.system.size() + p.user.size()) / 4.0;
                const double output = static_cast<double>(p.sent.size()) / 4.0 * 1.5 + 8.0;
                estimate += (input * price->input + output * price->output) / 1'000'000.0;
            }
            if (ask->action == in::Action::Translate)
                estimate *= kPipelinePasses;
        }
    }
    out[QStringLiteral("estimate")] = estimate;
    const double cap = m_wiring.agent.dailyCap();
    out[QStringLiteral("dailyCap")] = cap;
    out[QStringLiteral("dailyLeft")] = cap > 0 ? std::max(0.0, cap - m_wiring.agent.spentToday()) : -1.0;
    out[QStringLiteral("mode")] = QString::fromStdString(mode());
    return out;
}

bool InlineAiController::start(const QVariantMap &askMap, bool editor, int spanStart, int spanEnd,
                               const QString &fieldText)
{
    if (!on() || (m_run && m_run->engine && m_run->engine->running()))
        return false;
    std::string label;
    ai::Role role = ai::Role::Chat;
    const auto ask = askOf(askMap, &label, &role);
    if (!ask)
        return false;
    auto picked = pick(*ask, editor);
    if (!picked || picked->send.empty())
        return false;
    std::optional<std::pair<std::size_t, std::size_t>> span;
    if (editor && picked->send.size() == 1 && spanStart >= 0 && spanEnd > spanStart) {
        const core::Document *doc = documentOf(picked->document);
        const core::LineRecord *line = doc ? doc->line(picked->send.front()) : nullptr;
        if (line) {
            const QString text = qs(line->text);
            if (text == fieldText && spanEnd <= text.size()) {
                const std::size_t first = static_cast<std::size_t>(text.left(spanStart).toUtf8().size());
                const std::size_t last = static_cast<std::size_t>(text.left(spanEnd).toUtf8().size());
                span = std::pair{first, last};
            }
        }
    }
    return launch(askMap, std::move(*picked), span);
}

bool InlineAiController::launch(const QVariantMap &askMap, Picked picked,
                                std::optional<std::pair<std::size_t, std::size_t>> span)
{
    std::string label;
    ai::Role role = ai::Role::Chat;
    const auto ask = askOf(askMap, &label, &role);
    const core::Document *doc = documentOf(picked.document);
    if (!ask || !doc || picked.send.empty())
        return false;

    auto run = std::make_unique<Run>();
    run->document = picked.document;
    run->ask = askMap;
    run->parsed = *ask;
    run->role = role;
    run->label = label;
    run->mode = mode();
    run->span = span;
    run->skipped = picked.skipped;
    const int context = static_cast<int>(m_wiring.settings.integer(kContextLinesSetting));
    const bool translating = ask->action == in::Action::Translate;
    const application::EditSession *session = m_wiring.files.session(picked.document);
    run->lastRevision = session ? static_cast<std::int64_t>(session->revision()) : -1;
    run->translationMode = translating && session && application::translationMode(*session);
    if (run->translationMode)
        run->span.reset();
    std::vector<InlineRun::Job> jobs;
    std::vector<TranslationRun::Job> pipelineJobs;
    const auto allLines = context > 0 ? doc->lines() : std::vector<const core::LineRecord *>{};
    run->lines.reserve(picked.send.size());
    run->indexByKey.reserve(picked.send.size());
    if (translating)
        pipelineJobs.reserve(picked.send.size());
    else
        jobs.reserve(picked.send.size());
    std::uint64_t key = 1;
    for (const core::LineId id : picked.send) {
        const core::LineRecord *line = doc->line(id);
        if (!line)
            continue;
        run->indexByKey.emplace(key, run->lines.size());
        run->lines.push_back({key, id, line->text, {}, LineState::Waiting, {},
                              run->translationMode ? line->translation : line->text});
        const std::size_t row = doc->row(id).value_or(allLines.size());
        in::Prepared prepared = in::prepare(*ask, *line, neighboursOf(allLines, row, context), run->span);
        if (translating)
            pipelineJobs.push_back({key, std::move(prepared), str(line->actor), line->start.value.microseconds() / 1000,
                                    line->end.value.microseconds() / 1000});
        else
            jobs.push_back({key, std::move(prepared)});
        ++key;
    }

    if (ask->action == in::Action::Rewrite) {
        const QString typed = QString::fromStdString(ask->instruction);
        QStringList recent = m_wiring.settings.list(kRecentSetting);
        recent.removeAll(typed);
        recent.prepend(typed);
        m_wiring.settings.set(kRecentSetting, recent.mid(0, kRecentKept));
    }
    m_lastAsk = askMap;
    if (ask->action == in::Action::Translate)
        m_lastAsk[QStringLiteral("language")] = QString::fromStdString(ask->language);
    m_lastAsk[QStringLiteral("label")] = QString::fromStdString(label);

    m_run = std::move(run);
    InlineRun::Wiring w;
    w.requests = [this] { return m_wiring.ai.requests(); };
    w.config = [this]() -> const ai::Config * {
        const ai::Providers *providers = m_wiring.ai.providers();
        return providers ? &providers->config() : nullptr;
    };
    w.spend = [this](double dollars) { m_wiring.agent.spend(dollars); };
    w.overDailyCap = [this] {
        const double cap = m_wiring.agent.dailyCap();
        return cap > 0 && m_wiring.agent.spentToday() >= cap;
    };
    w.lineDone = [this](const InlineRun::Result &result) {
        if (!m_run)
            return;
        syncRevision();
        applyResult(result, documentOf(m_run->document));
        emit runChanged();
    };
    w.linesDone = [this](const std::vector<InlineRun::Result> &results) {
        if (!m_run)
            return;
        syncRevision();
        const core::Document *doc = documentOf(m_run->document);
        for (const InlineRun::Result &result : results)
            applyResult(result, doc);
        emit runChanged();
    };
    w.finished = [this](InlineRun::End end) {
        if (!m_run)
            return;
        m_run->end = end == InlineRun::End::Done      ? QStringLiteral("done")
                     : end == InlineRun::End::Stopped ? QStringLiteral("stopped")
                     : end == InlineRun::End::DailyCap ? QStringLiteral("dailyCap")
                                                       : QStringLiteral("noModel");
        for (Line &line : m_run->lines)
            if (line.state == LineState::Waiting)
                line.state = LineState::Dropped;
        if (m_run->mode != "manual") {
            std::vector<std::uint64_t> keys;
            for (const Line &line : m_run->lines)
                if (line.state == LineState::Changed)
                    keys.push_back(line.key);
            write(keys);
        }
        const QString why = m_run->end;
        QMetaObject::invokeMethod(this, [this] {
            if (m_run && m_run->engine && !m_run->engine->running()) {
                m_run->cost = m_run->engine->cost();
                m_run->costKnown = m_run->engine->costKnown();
                m_run->engine.reset();
            }
            emit runChanged();
        }, Qt::QueuedConnection);
        emit runChanged();
        emit finished(why);
    };
    w.parallel = kParallel;
    if (m_wiring.projectFolder)
        w.project = m_wiring.projectFolder(m_run->document).toStdString();
    if (translating)
        m_run->engine = translationRun(std::move(pipelineJobs), std::move(w), *ask);
    else
        m_run->engine = std::make_unique<InlineRun>(role, std::move(jobs), std::move(w));
    m_run->engine->start();
    emit changed();
    emit runChanged();
    return true;
}

std::unique_ptr<backends::ai::LineRun> InlineAiController::translationRun(std::vector<TranslationRun::Job> jobs,
                                                                          InlineRun::Wiring lines, const in::Ask &ask)
{
    TranslationRun::Wiring w;
    w.lines = std::move(lines);
    w.document = m_run->document.value;
    w.language = ask.language;
    if (m_wiring.sourceLanguage)
        w.sourceLanguage = m_wiring.sourceLanguage(m_run->document).trimmed().toStdString();
    const ai::Providers *providers = m_wiring.ai.providers();
    const ai::Config *config = providers ? &providers->config() : nullptr;
    const ProjectModels project = m_wiring.projectModels ? m_wiring.projectModels(m_run->document) : ProjectModels{};
    m_run->modelsWaitForTrust = project.waitingForTrust;
    const auto chosen = [config](const QString &named, ai::Role role) -> std::optional<ai::ModelRef> {
        const std::string text = named.trimmed().toStdString();
        if (const auto slash = text.find('/'); config && slash != std::string::npos && slash > 0 && slash + 1 < text.size()) {
            ai::ModelRef ref{text.substr(0, slash), text.substr(slash + 1)};
            if (config->provider(ref.providerId))
                return ref;
        }
        return config ? config->modelFor(role) : std::nullopt;
    };
    const auto translator = chosen(project.translator, ai::Role::Translator);
    const auto reviewer = chosen(project.reviewer, ai::Role::Reviewer);
    if (translator) {
        w.translator = *translator;
        w.reviewer = reviewer.value_or(*translator);
    }
    if (m_run->translationMode)
        if (const core::Document *doc = documentOf(m_run->document); doc && !m_run->lines.empty())
            if (const auto firstRow = doc->row(m_run->lines.front().id)) {
                const auto all = doc->lines();
                for (std::size_t row = *firstRow; row-- > 0 && w.before.size() < kBeforeKept;)
                    if (!all[row]->comment && !all[row]->translation.empty())
                        w.before.insert(w.before.begin(), str(in::stripped(all[row]->translation)));
            }
    w.progressed = [this](std::size_t done, std::size_t) {
        if (!m_run)
            return;
        m_run->pipelineDone = done;
        emit runChanged();
    };
    w.projectChanged = [this](std::vector<TranslationRun::ProjectFile> files) {
        if (m_run)
            m_run->projectFiles = std::move(files);
    };
    return std::make_unique<TranslationRun>(std::move(jobs), std::move(w));
}

void InlineAiController::syncRevision()
{
    const application::EditSession *session = m_wiring.files.session(m_run->document);
    const std::int64_t revision = session ? static_cast<std::int64_t>(session->revision()) : -1;
    if (revision == m_run->lastRevision)
        return;
    m_run->lastRevision = revision;
    dropEdited();
}

void InlineAiController::applyResult(const InlineRun::Result &result, const core::Document *doc)
{
    const auto idxIt = m_run->indexByKey.find(result.key);
    if (idxIt == m_run->indexByKey.end())
        return;
    Line &target = m_run->lines[idxIt->second];
    if (result.error) {
        target.state = LineState::Failed;
        target.error = result.error->detail.empty() ? QString::fromLatin1(ai::errorKindId(result.error->kind))
                                                    : QString::fromStdString(result.error->detail);
        return;
    }
    target.needsReview = result.needsReview;
    target.issues.clear();
    for (const std::string &issue : result.issues)
        target.issues.push_back(QString::fromStdString(issue));
    switch (result.answer.outcome) {
    case in::Outcome::Changed:
        target.state = LineState::Changed;
        target.after = result.answer.text;
        break;
    case in::Outcome::Same: target.state = LineState::Same; break;
    case in::Outcome::DroppedTag: target.state = LineState::DroppedTag; break;
    case in::Outcome::Empty: target.state = LineState::Empty; break;
    }
    if (target.state == LineState::Changed) {
        const core::LineRecord *now = doc ? doc->line(target.id) : nullptr;
        if (!now || now->text != target.before)
            target.state = LineState::Edited;
    }
}

void InlineAiController::refreshed()
{
    updateMaxCps();
    if (!m_run)
        return;
    const application::EditSession *session = m_wiring.files.session(m_run->document);
    const std::int64_t revision = session ? static_cast<std::int64_t>(session->revision()) : -1;
    if (revision == m_run->lastRevision)
        return;
    m_run->lastRevision = revision;
    dropEdited();
    emit runChanged();
}

void InlineAiController::dropEdited()
{
    if (!m_run || !m_run->engine)
        return;
    const core::Document *doc = documentOf(m_run->document);
    for (Line &line : m_run->lines) {
        if (line.state != LineState::Waiting && line.state != LineState::Changed)
            continue;
        const core::LineRecord *now = doc ? doc->line(line.id) : nullptr;
        if (now && now->text == line.before)
            continue;
        if (line.state == LineState::Waiting)
            m_run->engine->drop(line.key);
        line.state = LineState::Edited;
    }
}

bool InlineAiController::write(const std::vector<std::uint64_t> &keys)
{
    if (!m_run)
        return false;
    application::EditSession *session = m_wiring.files.session(m_run->document);
    if (!session)
        return false;
    const core::Document &doc = session->document();
    const absl::flat_hash_set<std::uint64_t> wanted(keys.begin(), keys.end());
    Json edits = Json::array();
    std::vector<Line *> written;
    for (Line &line : m_run->lines) {
        if (line.state != LineState::Changed || !wanted.contains(line.key))
            continue;
        const core::LineRecord *now = doc.line(line.id);
        if (!now || now->text != line.before) {
            line.state = LineState::Edited;
            continue;
        }
        Json fields = m_run->translationMode ? Json::object({{"translation", str(line.after)}})
                                             : Json::object({{"text", str(line.after)}});
        if (m_run->translationMode && line.needsReview)
            fields["unconfirmed"] = true;
        edits.push(Json::object({{"op", "set_line"}, {"line", Json(line.id.value)}, {"fields", std::move(fields)}}));
        written.push_back(&line);
    }
    if (written.empty())
        return false;
    const QString name = QCoreApplication::translate("HikariSub.InlineAi", "%1 (%n line(s))", nullptr,
                                                   static_cast<int>(written.size())).arg(QString::fromStdString(m_run->label));
    QString turn = QString::fromStdString(m_run->label);
    if (!m_run->parsed.instruction.empty() && m_run->parsed.action != in::Action::Custom)
        turn += QStringLiteral(" · ") + QString::fromStdString(m_run->parsed.instruction);
    else if (m_run->parsed.action == in::Action::Translate)
        turn += QStringLiteral(" · ") + QString::fromStdString(m_run->parsed.language);
    m_wiring.review.beginTurn(kCallerId, turn.toStdString());
    api::Caller caller{kCallerId, "AI", false, {m_run->document}, true};
    auto ok = std::make_shared<bool>(false);
    m_wiring.api.call(caller, "document.apply",
                      Json::object({{"document", Json(m_run->document.value)},
                                    {"revision", Json(session->revision())},
                                    {"name", name.toStdString()},
                                    {"edits", std::move(edits)}}),
                      [ok](api::Result result) { *ok = result.has_value(); });
    for (Line *line : written)
        line->state = *ok ? LineState::Written : LineState::Failed;
    if (*ok)
        writeProjectFiles();
    return *ok;
}

void InlineAiController::writeProjectFiles()
{
    const std::vector<TranslationRun::ProjectFile> files = std::exchange(m_run->projectFiles, {});
    api::Caller caller{kCallerId, "AI", false, {m_run->document}, true};
    for (const TranslationRun::ProjectFile &file : files)
        m_wiring.api.call(caller, "translation.project_write",
                          Json::object({{"document", Json(m_run->document.value)},
                                        {"file", file.name},
                                        {"data", file.data}}),
                          [](api::Result) {});
}

void InlineAiController::stop()
{
    if (m_run && m_run->engine)
        m_run->engine->stop();
}

bool InlineAiController::apply(const QVariantList &keys)
{
    if (!m_run || (m_run->engine && m_run->engine->running()))
        return false;
    std::vector<std::uint64_t> chosen;
    for (const QVariant &k : keys)
        chosen.push_back(k.toULongLong());
    const bool ok = write(chosen);
    closeResults();
    emit runChanged();
    return ok;
}

void InlineAiController::closeResults()
{
    for (Line &line : m_run->lines) {
        if (line.state == LineState::Changed)
            line.state = LineState::Dropped;
        else if (line.state == LineState::Edited)
            line.after.clear();
    }
}

void InlineAiController::discard()
{
    if (!m_run || (m_run->engine && m_run->engine->running()))
        return;
    closeResults();
    emit runChanged();
}

bool InlineAiController::retry()
{
    if (!m_run || (m_run->engine && m_run->engine->running()))
        return false;
    std::vector<core::LineId> lines;
    for (const Line &line : m_run->lines)
        if (line.state == LineState::Failed || line.state == LineState::DroppedTag || line.state == LineState::Empty)
            lines.push_back(line.id);
    if (lines.empty())
        return false;
    const auto ask = askOf(m_run->ask, nullptr, nullptr);
    if (!ask)
        return false;
    auto picked = pick(*ask, m_run->document, std::move(lines));
    if (!picked || picked->send.empty())
        return false;
    const QVariantMap askMap = m_run->ask;
    const auto span = m_run->span;
    return launch(askMap, std::move(*picked), span);
}

void InlineAiController::dismiss()
{
    if (m_run && !(m_run->engine && m_run->engine->running())) {
        m_run->dismissed = true;
        emit runChanged();
    }
}

void InlineAiController::show(qulonglong key)
{
    if (!m_run || !m_wiring.select)
        return;
    if (const auto it = m_run->indexByKey.find(static_cast<std::uint64_t>(key)); it != m_run->indexByKey.end())
        m_wiring.select(m_run->document, m_run->lines[it->second].id);
}

bool InlineAiController::repeatLast(bool editor)
{
    if (m_lastAsk.isEmpty())
        return false;
    return start(m_lastAsk, editor);
}

QVariantMap InlineAiController::progress() const
{
    QVariantMap out;
    const bool running = m_run && m_run->engine && m_run->engine->running();
    out[QStringLiteral("running")] = running;
    if (!m_run)
        return out;
    std::size_t done = 0, total = 0;
    for (const Line &line : m_run->lines) {
        if (line.state == LineState::Dropped && running)
            continue;
        if (line.state == LineState::Edited && line.after.empty())
            continue;
        ++total;
        if (line.state != LineState::Waiting)
            ++done;
    }
    done = std::max(done, std::min(m_run->pipelineDone, total));
    out[QStringLiteral("action")] = m_run->ask.value(QStringLiteral("action"));
    out[QStringLiteral("label")] = QString::fromStdString(m_run->label);
    out[QStringLiteral("done")] = static_cast<int>(done);
    out[QStringLiteral("total")] = static_cast<int>(total);
    out[QStringLiteral("cost")] = m_run->engine ? m_run->engine->cost() : m_run->cost;
    out[QStringLiteral("costKnown")] = m_run->engine ? m_run->engine->costKnown() : m_run->costKnown;
    out[QStringLiteral("mode")] = QString::fromStdString(m_run->mode);
    out[QStringLiteral("end")] = m_run->end;
    const ai::Providers *providers = m_wiring.ai.providers();
    const auto model = providers ? providers->config().modelFor(m_run->role) : std::nullopt;
    out[QStringLiteral("role")] = inlineRoleId(m_run->role);
    out[QStringLiteral("model")] = model ? QString::fromStdString(model->modelId) : QString();
    return out;
}

QVariantList InlineAiController::results() const
{
    QVariantList out;
    if (!m_run || m_run->mode != "manual" || (m_run->engine && m_run->engine->running()))
        return out;
    const core::Document *doc = documentOf(m_run->document);
    std::optional<std::size_t> lineCount;
    const auto rowNumber = [&](core::LineId id) {
        if (!doc)
            return 0;
        if (const auto r = doc->row(id))
            return static_cast<int>(*r) + 1;
        if (!lineCount)
            lineCount = doc->lines().size();
        return static_cast<int>(*lineCount) + 1;
    };
    for (const Line &line : m_run->lines) {
        if (line.state != LineState::Changed && line.state != LineState::Edited)
            continue;
        if (line.after.empty())
            continue;
        const core::LineRecord *now = doc ? doc->line(line.id) : nullptr;
        QVariantMap r;
        r[QStringLiteral("key")] = QVariant::fromValue<qulonglong>(line.key);
        r[QStringLiteral("row")] = rowNumber(line.id);
        r[QStringLiteral("diff")] = ui::diffHtml(qs(in::stripped(line.previous)), qs(in::stripped(line.after)));
        r[QStringLiteral("needsReview")] = line.needsReview;
        r[QStringLiteral("issues")] = line.issues;
        r[QStringLiteral("stale")] = line.state == LineState::Edited || !now || now->text != line.before;
        out.push_back(r);
    }
    return out;
}

QVariantMap InlineAiController::notice() const
{
    QVariantMap out;
    if (!m_run || m_run->dismissed || (m_run->engine && m_run->engine->running()))
        return out;
    const core::Document *doc = documentOf(m_run->document);
    std::optional<std::size_t> lineCount;
    const auto rowNumber = [&](core::LineId id) {
        if (!doc)
            return 0;
        if (const auto r = doc->row(id))
            return static_cast<int>(*r) + 1;
        if (!lineCount)
            lineCount = doc->lines().size();
        return static_cast<int>(*lineCount) + 1;
    };
    QVariantList failed, same, edited, review;
    for (const Line &line : m_run->lines) {
        const int row = rowNumber(line.id);
        if (line.needsReview && (line.state == LineState::Written || line.state == LineState::Changed))
            review.push_back(row);
        switch (line.state) {
        case LineState::Failed:
        case LineState::DroppedTag:
        case LineState::Empty: {
            QVariantMap f;
            f[QStringLiteral("row")] = row;
            f[QStringLiteral("why")] = line.state == LineState::DroppedTag ? QStringLiteral("tag")
                                       : line.state == LineState::Empty    ? QStringLiteral("empty")
                                                                           : QStringLiteral("failed");
            f[QStringLiteral("detail")] = line.error;
            failed.push_back(f);
            break;
        }
        case LineState::Same: same.push_back(row); break;
        case LineState::Edited: edited.push_back(row); break;
        default: break;
        }
    }
    if (failed.isEmpty() && same.isEmpty() && edited.isEmpty() && review.isEmpty() && !m_run->modelsWaitForTrust &&
        m_run->skipped == 0 && m_run->end == QLatin1String("done"))
        return out;
    out[QStringLiteral("review")] = review;
    out[QStringLiteral("unconfirmed")] = m_run->translationMode;
    out[QStringLiteral("modelsWaitForTrust")] = m_run->modelsWaitForTrust;
    out[QStringLiteral("failed")] = failed;
    out[QStringLiteral("same")] = same;
    out[QStringLiteral("edited")] = edited;
    out[QStringLiteral("skipped")] = static_cast<int>(m_run->skipped);
    out[QStringLiteral("end")] = m_run->end;
    out[QStringLiteral("label")] = QString::fromStdString(m_run->label);
    return out;
}

std::optional<InlineAiController::SynonymTarget> InlineAiController::synonymTarget(int selectionStart, int selectionEnd,
                                                                                 const QString &fieldText) const
{
    const auto document = m_wiring.workspace.editingTarget();
    const application::EditSession *session = document ? m_wiring.files.session(*document) : nullptr;
    const auto active = session ? session->selection().active : std::nullopt;
    const core::LineRecord *line = active ? session->document().line(*active) : nullptr;
    if (!line || line->comment || qs(line->text) != fieldText)
        return std::nullopt;
    const auto word = wordToReplace(fieldText, selectionStart, selectionEnd);
    if (!word)
        return std::nullopt;
    const auto bytes = [&](qsizetype at) { return static_cast<std::size_t>(fieldText.left(at).toUtf8().size()); };
    return SynonymTarget{*document, *active, {bytes(word->first), bytes(word->second)}};
}

QString InlineAiController::synonymWord(int selectionStart, int selectionEnd, const QString &fieldText) const
{
    const auto target = synonymTarget(selectionStart, selectionEnd, fieldText);
    if (!target)
        return {};
    const std::u8string_view text = documentOf(target->document)->line(target->line)->text;
    return qs(text.substr(target->bytes.first, target->bytes.second - target->bytes.first));
}

bool InlineAiController::suggestSynonyms(int selectionStart, int selectionEnd, const QString &fieldText)
{
    cancelSynonyms();
    const auto target = synonymTarget(selectionStart, selectionEnd, fieldText);
    backends::ai::AiRequests *requests = on() ? m_wiring.ai.requests() : nullptr;
    if (!target || !requests || !ready().value(QStringLiteral("chat")).toBool())
        return false;
    const core::Document &doc = *documentOf(target->document);
    const core::LineRecord &line = *doc.line(target->line);
    auto asked = std::make_unique<Synonyms>();
    asked->target = *target;
    asked->lineTextWhenAsked = line.text;
    asked->word = qs(std::u8string_view(line.text).substr(target->bytes.first, target->bytes.second - target->bytes.first));
    asked->state = QStringLiteral("finding");
    const double cap = m_wiring.agent.dailyCap();
    if (cap > 0 && m_wiring.agent.spentToday() >= cap) {
        asked->state = QStringLiteral("dailyCap");
        m_synonyms = std::move(asked);
        emit synonymsChanged();
        return true;
    }
    const int context = static_cast<int>(m_wiring.settings.integer(kContextLinesSetting));
    const auto allLines = context > 0 ? doc.lines() : std::vector<const core::LineRecord *>{};
    const in::Prepared prepared =
        in::prepareSynonyms(line, neighboursOf(allLines, doc.row(line.id).value_or(allLines.size()), context), target->bytes);
    m_synonyms = std::move(asked);
    Synonyms *pending = m_synonyms.get();
    const std::string project = m_wiring.projectFolder ? m_wiring.projectFolder(target->document).toStdString() : std::string();
    const QPointer<InlineAiController> self(this);
    const ai::StreamId stream = requests->complete(
        ai::Role::Chat, backends::ai::inlineRequest(prepared),
        [self, pending](const ai::Event &event) {
            if (!self || self->m_synonyms.get() != pending)
                return;
            const auto *finished = std::get_if<ai::Finished>(&event);
            const auto *failed = std::get_if<ai::Failed>(&event);
            if (!finished && !failed)
                return;
            if (finished) {
                const ai::Providers *providers = self->m_wiring.ai.providers();
                const ai::Config *config = providers ? &providers->config() : nullptr;
                const auto model = config ? config->modelFor(ai::Role::Chat) : std::nullopt;
                if (const auto cost = model ? ai::costOf(finished->usage, backends::ai::priceOf(config, *model)) : std::nullopt)
                    self->m_wiring.agent.spend(*cost);
                const std::u8string word(reinterpret_cast<const char8_t *>(pending->word.toUtf8().constData()),
                                         static_cast<std::size_t>(pending->word.toUtf8().size()));
                for (const std::u8string &synonym : in::readSynonyms(finished->text, word))
                    pending->words << qs(synonym);
                pending->state = pending->words.isEmpty() ? QStringLiteral("none") : QStringLiteral("found");
            } else {
                pending->state = QStringLiteral("failed");
                pending->error = failed->error.detail.empty() ? QString::fromLatin1(ai::errorKindId(failed->error.kind))
                                                              : QString::fromStdString(failed->error.detail);
            }
            pending->stream = 0;
            emit self->synonymsChanged();
        },
        project);
    if (m_synonyms.get() == pending && pending->state == QLatin1String("finding"))
        pending->stream = stream;
    emit synonymsChanged();
    return true;
}

QVariantMap InlineAiController::synonyms() const
{
    if (!m_synonyms)
        return {};
    return {{QStringLiteral("state"), m_synonyms->state},
            {QStringLiteral("word"), m_synonyms->word},
            {QStringLiteral("words"), m_synonyms->words},
            {QStringLiteral("error"), m_synonyms->error}};
}

bool InlineAiController::useSynonym(const QString &word)
{
    if (!m_synonyms || !m_synonyms->words.contains(word))
        return false;
    const Synonyms asked = std::move(*m_synonyms);
    m_synonyms.reset();
    emit synonymsChanged();
    application::EditSession *session = m_wiring.files.session(asked.target.document);
    const core::LineRecord *line = session ? session->document().line(asked.target.line) : nullptr;
    if (!line || line->text != asked.lineTextWhenAsked)
        return false;
    const std::u8string_view before = asked.lineTextWhenAsked;
    const std::string text = str(before.substr(0, asked.target.bytes.first)) + word.toStdString() +
                             str(before.substr(asked.target.bytes.second));
    const QString name = QCoreApplication::translate("HikariSub.InlineAi", "Synonym");
    m_wiring.review.beginTurn(kCallerId, (name + QStringLiteral(" · ") + asked.word + QStringLiteral(" → ") + word).toStdString());
    api::Caller caller{kCallerId, "AI", false, {asked.target.document}, true};
    bool ok = false;
    m_wiring.api.call(caller, "document.apply",
                      Json::object({{"document", Json(asked.target.document.value)},
                                    {"revision", Json(session->revision())},
                                    {"name", name.toStdString()},
                                    {"edits", Json::array({Json::object({{"op", "set_line"},
                                                                         {"line", Json(asked.target.line.value)},
                                                                         {"fields", Json::object({{"text", text}})}})})}}),
                      [&ok](api::Result result) { ok = result.has_value(); });
    return ok;
}

void InlineAiController::cancelSynonyms()
{
    if (!m_synonyms)
        return;
    const ai::StreamId stream = m_synonyms->stream;
    m_synonyms.reset();
    if (backends::ai::AiRequests *requests = stream ? m_wiring.ai.requests() : nullptr)
        requests->cancel(stream);
    emit synonymsChanged();
}

}
