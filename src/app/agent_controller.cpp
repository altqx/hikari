#include "hikari/app/agent_controller.h"

#include "hikari/app/ai_scripts.h"
#include "hikari/app/automation_shell.h"

#include "hikari/app/ai_features.h"
#include "hikari/app/model_picker.h"
#include "hikari/application/ai_review.h"
#include "hikari/application/document_files.h"
#include "hikari/backends/ai_agent.h"
#include "hikari/backends/ai_requests.h"
#include "hikari/backends/desktop_handoff.h"
#include "cited_answer.h"
#include "search_suggestions_view.h"
#include "settings_store.h"

#include <QCoreApplication>
#include <QDateTime>
#include <QDir>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QSaveFile>

#include <algorithm>
#include <array>

namespace hikari::app {

namespace ai = hikari::application::ai;
using backends::ai::AgentMode;
using backends::ai::AgentThread;
using backends::ai::AgentThreads;
using api::Json;

namespace {

QString qs(const std::string &s)
{
    return QString::fromStdString(s);
}

struct AgentModel {
    const char *program;
    const char *name;
    ai::ModelRef ref() const { return {std::string(backends::ai::kAgentProviderPrefix) + program, ""}; }
    QString text() const { return QCoreApplication::translate("HikariSub.Agent", name); }
};

const std::array kAgentModels{AgentModel{"claude", QT_TRANSLATE_NOOP("HikariSub.Agent", "Claude Code")},
                              AgentModel{"codex", QT_TRANSLATE_NOOP("HikariSub.Agent", "Codex")}};

ai::ModelRef acpRef(const AiFeatures::AcpAgent &agent)
{
    return {std::string(backends::ai::kAgentProviderPrefix) + "acp:" + agent.id.toStdString(), ""};
}

QString modelValue(const ai::ModelRef &ref)
{
    return qs(ref.providerId) + QLatin1Char('\t') + qs(ref.modelId);
}

QString failureText(const AgentThreads::AgentModelsFailure &failure)
{
    using Kind = AgentThreads::AgentModelsFailure::Kind;
    switch (failure.kind) {
    case Kind::Refused:
        return QCoreApplication::translate("HikariSub.Agent", "This agent can’t start here");
    case Kind::NoComponent:
        return QCoreApplication::translate("HikariSub.Agent", "AI component isn’t ready");
    case Kind::TimedOut:
        return QCoreApplication::translate("HikariSub.Agent", "It took longer than 30 seconds.");
    case Kind::Failed:
        break;
    }
    return failure.detail.empty() ? QCoreApplication::translate("HikariSub.Agent", "The agent sent no list.")
                                  : qs(failure.detail);
}

const ai::Model *modelIn(const ai::Config &config, const ai::ModelRef &ref)
{
    const ai::Provider *provider = config.provider(ref.providerId);
    if (!provider)
        return nullptr;
    const auto it = std::ranges::find(provider->models, ref.modelId, &ai::Model::id);
    return it == provider->models.end() ? nullptr : &*it;
}

QString dayOf(std::int64_t ms, const QDate &today)
{
    const QDate day = QDateTime::fromMSecsSinceEpoch(ms).date();
    if (day == today)
        return QStringLiteral("today");
    if (day == today.addDays(-1))
        return QStringLiteral("yesterday");
    return day.toString(Qt::ISODate);
}

QVariantMap variantOf(const std::string &dump)
{
    return QJsonDocument::fromJson(QByteArray::fromStdString(dump)).object().toVariantMap();
}

std::string at(const Json &item, std::string_view key)
{
    const Json *value = item.find(key);
    return value && value->isString() ? value->asString() : std::string();
}

}

int AgentItemsModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : static_cast<int>(m_items.size());
}

QVariant AgentItemsModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() >= rowCount())
        return {};
    const QVariantMap &item = m_items[static_cast<std::size_t>(index.row())];
    if (role == KindRole)
        return item.value(QStringLiteral("kind"));
    if (role == ItemRole)
        return item;
    return {};
}

QHash<int, QByteArray> AgentItemsModel::roleNames() const
{
    return {{KindRole, "kind"}, {ItemRole, "item"}};
}

void AgentItemsModel::update(std::vector<std::string> items)
{
    const std::size_t kept = std::min(items.size(), m_dumps.size());
    std::size_t same = 0;
    while (same < kept && items[same] == m_dumps[same])
        ++same;
    if (items.size() < m_dumps.size() && same < items.size()) {
        beginResetModel();
        m_dumps = std::move(items);
        m_items.clear();
        for (const std::string &d : m_dumps)
            m_items.push_back(variantOf(d));
        endResetModel();
        return;
    }
    if (items.size() < m_dumps.size()) {
        beginRemoveRows({}, static_cast<int>(items.size()), static_cast<int>(m_dumps.size()) - 1);
        m_dumps.resize(items.size());
        m_items.resize(items.size());
        endRemoveRows();
    }
    for (std::size_t i = same; i < kept && i < m_dumps.size(); ++i) {
        if (items[i] == m_dumps[i])
            continue;
        m_dumps[i] = items[i];
        m_items[i] = variantOf(items[i]);
        emit dataChanged(index(static_cast<int>(i)), index(static_cast<int>(i)));
    }
    if (items.size() > m_dumps.size()) {
        beginInsertRows({}, static_cast<int>(m_dumps.size()), static_cast<int>(items.size()) - 1);
        for (std::size_t i = m_dumps.size(); i < items.size(); ++i) {
            m_items.push_back(variantOf(items[i]));
            m_dumps.push_back(std::move(items[i]));
        }
        endInsertRows();
    }
}

AgentController::AgentController(Wiring wiring, QObject *parent) : QObject(parent), m_wiring(std::move(wiring))
{
    connect(&m_wiring.ai, &AiFeatures::switched, this, &AgentController::apply);
    connect(&m_wiring.ai, &AiFeatures::providersChanged, this, &AgentController::modelsChanged);
    for (const QString &saved : m_wiring.settings.list(kAgentModelsSetting)) {
        const QJsonObject entry = QJsonDocument::fromJson(saved.toUtf8()).object();
        AgentModelList &list = m_agentModels[entry.value(QStringLiteral("agent")).toString().toStdString()];
        for (const QJsonValue &m : entry.value(QStringLiteral("models")).toArray())
            list.models.emplace_back(m[QStringLiteral("id")].toString(), m[QStringLiteral("name")].toString());
    }
    connect(&m_wiring.ai, &AiFeatures::agentEnding, this, [this](const QString &agent) {
        if (const auto listed = m_agentModels.find(agent.toStdString()); listed != m_agentModels.end())
            listed->second.asked = false;
        if (m_threads)
            m_threads->endAgent(agent.toStdString());
    });
    connect(&m_wiring.settings, &ui::SettingsStore::changed, this, [this](const QString &id) {
        if (id == QLatin1String(kAgentModelsSetting))
            return;
        if (id.startsWith(QLatin1String("ai.agent.")))
            emit settingsChanged();
        if (id.startsWith(QLatin1String("ai.")))
            emit modelsChanged();
    });
    m_busySource = m_wiring.ai.addBusySource([this] { return running(); });
    apply();
}

AgentController::~AgentController()
{
    m_wiring.ai.removeBusySource(m_busySource);
    m_threads.reset();
}

bool AgentController::on() const
{
    return m_threads != nullptr;
}

void AgentController::apply()
{
    if (m_wiring.ai.on() == on())
        return;
    for (auto &[agent, list] : m_agentModels)
        list.loading = list.asked = false;
    if (!m_wiring.ai.on()) {
        m_threads.reset();
        m_store.reset();
        m_attached.clear();
        m_current.clear();
        m_items.update({});
    } else {
        const QString folder = m_wiring.userFolder.isEmpty() ? QString() : m_wiring.userFolder + QStringLiteral("/ai/threads");
        m_store = std::make_unique<backends::ai::ThreadStore>(folder);
        AgentThreads::Wiring w;
        w.requests = [this] { return m_wiring.ai.requests(); };
        w.agentHost = [this] { return m_wiring.ai.sidecarForMcp(); };
        w.config = [this]() -> const ai::Config * {
            const ai::Providers *providers = m_wiring.ai.providers();
            return providers ? &providers->config() : nullptr;
        };
        w.api = &m_wiring.api;
        w.defaults = [this] {
            return AgentThreads::Defaults{
                backends::ai::agentModeFromId(m_wiring.settings.text(kModeSetting).toStdString()).value_or(AgentMode::Auto),
                threadCap(), dailyCap(), autoCompact()};
        };
        w.beginTurn = [this](const std::string &caller, const std::string &label, std::uint64_t parentTurn) {
            return m_wiring.review.beginTurn(caller, label, parentTurn);
        };
        w.agents = [this] {
            std::vector<std::pair<std::string, std::string>> out;
            for (const AgentModel &agent : kAgentModels)
                if (m_wiring.ai.agentFound(QString::fromLatin1(agent.program)))
                    out.emplace_back(agent.program, agent.name);
            for (const AiFeatures::AcpAgent &acp : m_wiring.ai.acpAgents())
                out.emplace_back("acp:" + acp.id.toStdString(), acp.name.toStdString());
            return out;
        };
        w.scopeChars = [this](const backends::ai::TaskScope &scope) {
            auto chars = std::make_shared<std::size_t>(0);
            api::Caller reader{.id = "ai:estimate", .label = "AI", .attached = {scope.document}, .reviewed = true};
            Json fields = Json::array({Json("text")});
            Json params = Json::object({{"document", static_cast<std::int64_t>(scope.document.value)}, {"fields", fields}});
            if (!scope.lines.empty()) {
                Json ids = Json::array();
                for (const std::int64_t id : scope.lines)
                    ids.push(id);
                params["ids"] = std::move(ids);
            } else {
                params["limit"] = 5000;
            }
            m_wiring.api.call(reader, scope.lines.empty() ? "lines.list" : "lines.get", params,
                              [chars](const api::Result &result) {
                                  const Json *lines = result ? result->find("lines") : nullptr;
                                  if (lines && lines->isArray())
                                      for (const Json &line : lines->asArray())
                                          if (const Json *text = line.find("text"); text && text->isString())
                                              *chars += text->asString().size();
                              });
            return *chars;
        };
        w.editingTarget = [this] { return m_wiring.workspace.editingTarget(); };
        w.documentTitle = [this](application::DocumentId document) {
            const std::string *title = m_wiring.workspace.title(document);
            return title ? *title : std::string();
        };
        w.safeFolders = [this] { return safeFolders(); };
        w.project = [this] { return m_wiring.project ? m_wiring.project().toStdString() : std::string(); };
        w.agentRefusal = [this](const std::string &agent) {
            return m_wiring.ai.agentRefusal(QString::fromStdString(agent)).toStdString();
        };
        w.instructions = [this](const std::string &project) {
            return backends::ai::joinInstructions(backends::ai::agentsFileText(m_wiring.userFolder),
                                                  backends::ai::agentsFileText(qs(project)));
        };
        w.now = m_wiring.now;
        if (m_wiring.scripts)
            w.scriptNeeds = [scripts = m_wiring.scripts](const std::string &script) { return scripts->needs(script); };
        m_threads = std::make_unique<AgentThreads>(std::move(w), m_store.get());
        connect(m_threads.get(), &AgentThreads::threadsChanged, this, [this] {
            if (!m_current.empty() && !m_threads->thread(m_current))
                select({});
            emit threadsChanged();
        });
        connect(m_threads.get(), &AgentThreads::threadChanged, this, [this](const QString &id) {
            emit threadsChanged();
            const AgentThread *changed = m_threads->thread(id.toStdString());
            if (id.toStdString() == m_current || (changed && changed->task && changed->task->parent == m_current))
                refreshThread();
        });
        connect(m_threads.get(), &AgentThreads::summarised, this, [this](const QString &from, const QString &to) {
            if (from.toStdString() == m_current)
                select(to.toStdString());
        });
        connect(m_threads.get(), &AgentThreads::asked, this, [this](quint64 ask) {
            if (const auto it = m_threads->asks().find(ask); it != m_threads->asks().end())
                emit asked(qs(it->second.thread));
        });
        const auto all = m_threads->threads();
        select(all.empty() ? std::string() : all.front()->id);
    }
    emit switched();
    emit threadsChanged();
    emit modelsChanged();
}

void AgentController::select(std::string id)
{
    m_current = std::move(id);
    m_items.update({});
    refreshThread();
    emit currentChanged();
}

Json AgentController::childCard(const AgentThread &child) const
{
    const backends::ai::AgentTask &task = *child.task;
    const bool running = task.status == backends::ai::TaskStatus::Running;
    Json lines = Json::array();
    for (const std::int64_t id : task.lines)
        lines.push(id);
    return Json::object({{"id", child.id},
                         {"task", task.id},
                         {"title", child.title},
                         {"target", task.target},
                         {"status", running && m_threads->needsYou(child)
                                        ? std::string("needs_you")
                                        : std::string(backends::ai::taskStatusId(task.status))},
                         {"stoppedFor", task.stoppedFor},
                         {"cost", child.cost},
                         {"costUnknown", child.costUnknown},
                         {"document", task.documentTitle},
                         {"lines", std::move(lines)}});
}

void AgentController::refreshThread()
{
    std::vector<std::string> dumps;
    const AgentThread *t = m_threads && !m_current.empty() ? m_threads->thread(m_current) : nullptr;
    if (!t) {
        m_items.update({});
        emit threadChanged();
        return;
    }
    std::optional<Json> group;
    std::vector<const AgentThread *> grouped;
    const auto close = [&] {
        if (!group)
            return;
        dumps.push_back(group->dump());
        group.reset();
        for (const AgentThread *child : grouped)
            for (const Json &item : child->items.asArray()) {
                const Json *kind = item.find("kind");
                const Json *status = item.find("status");
                if (kind && kind->isString() && status && status->isString() && status->asString() == "open" &&
                    (kind->asString() == "ask" || kind->asString() == "proposal" || kind->asString() == "script")) {
                    Json copy = item;
                    copy["fromChild"] = child->title;
                    copy["childId"] = child->id;
                    dumps.push_back(copy.dump());
                }
            }
        grouped.clear();
    };
    for (const Json &item : t->items.asArray()) {
        const Json *kind = item.find("kind");
        if (!kind || !kind->isString() || kind->asString() != "task") {
            close();
            dumps.push_back(item.dump());
            continue;
        }
        const Json *childId = item.find("child");
        const AgentThread *child = childId && childId->isString() ? m_threads->thread(childId->asString()) : nullptr;
        if (!child || !child->task)
            continue;
        if (!group)
            group = Json::object({{"kind", "tasks"}, {"children", Json::array()}});
        (*group)["children"].push(childCard(*child));
        grouped.push_back(child);
    }
    close();
    m_items.update(std::move(dumps));
    emit threadChanged();
}

void AgentController::stopChild(const QString &id)
{
    if (m_threads)
        m_threads->stop(id.toStdString());
}

void AgentController::stopChildren()
{
    if (!m_threads)
        return;
    for (const AgentThread *child : m_threads->children(m_current))
        m_threads->stop(child->id);
}

void AgentController::openParent()
{
    const AgentThread *t = m_threads && !m_current.empty() ? m_threads->thread(m_current) : nullptr;
    if (t && t->task)
        select(t->task->parent);
}

bool AgentController::ready() const
{
    const ai::Providers *providers = m_wiring.ai.providers();
    const bool anyModel = providers && std::ranges::any_of(providers->config().providers,
                                                           [](const ai::Provider &p) { return !p.models.empty(); });
    return anyModel || foundAgent().has_value();
}

std::optional<ai::ModelRef> AgentController::foundAgent() const
{
    for (const AgentModel &agent : kAgentModels)
        if (m_wiring.ai.offersAgent(QString::fromLatin1(agent.program)))
            return agent.ref();
    if (const auto acp = m_wiring.ai.acpAgents(); !acp.empty())
        return acpRef(acp.front());
    return std::nullopt;
}

QString AgentController::modelTextOf(const ai::ModelRef &ref) const
{
    const ai::Providers *providers = m_wiring.ai.providers();
    if (const ai::Model *m = providers ? modelIn(providers->config(), ref) : nullptr)
        return qs(m->name.empty() ? m->id : m->name);
    const auto &acpAgents = m_wiring.ai.acpAgents();
    for (const AiFeatures::AcpAgent &acp : acpAgents)
        if (acpRef(acp) == ref)
            return acp.name;
    const auto program = backends::ai::externalAgentOf(ref);
    if (!program)
        return qs(ref.modelId);
    QString name = qs(*program);
    for (const AiFeatures::AcpAgent &acp : acpAgents)
        if (acpRef(acp).providerId == ref.providerId)
            name = acp.name;
    if (const auto agent = std::ranges::find(kAgentModels, *program, [](const AgentModel &a) { return std::string(a.program); });
        agent != kAgentModels.end())
        name = agent->text();
    if (ref.modelId.empty())
        return name;
    QString model = qs(ref.modelId);
    if (const auto known = m_agentModels.find(*program); known != m_agentModels.end())
        for (const auto &[id, text] : known->second.models)
            if (id == model)
                model = text;
    return name + QStringLiteral(" · ") + model;
}

bool AgentController::agentFound(const std::string &agent) const
{
    if (agent.starts_with("acp:"))
        return std::ranges::any_of(m_wiring.ai.acpAgents(),
                                   [&](const AiFeatures::AcpAgent &a) { return "acp:" + a.id.toStdString() == agent; });
    return m_wiring.ai.offersAgent(qs(agent));
}

QVariantList AgentController::agents() const
{
    QVariantList out;
    for (const QVariant &row : models())
        if (const QVariantMap m = row.toMap(); !m.value(QStringLiteral("agent")).toString().isEmpty())
            out.push_back(m);
    return out;
}

QVariantMap AgentController::agentModels(const QString &agent) const
{
    const auto it = m_agentModels.find(agent.toStdString());
    if (it == m_agentModels.end())
        return {{QStringLiteral("loading"), false}, {QStringLiteral("models"), QVariantList()}};
    const std::string provider = std::string(backends::ai::kAgentProviderPrefix) + agent.toStdString();
    QVariantList models;
    for (const auto &[id, name] : it->second.models)
        models.push_back(QVariantMap{{QStringLiteral("value"), modelValue({provider, id.toStdString()})},
                                     {QStringLiteral("text"), name}});
    return {{QStringLiteral("loading"), it->second.loading}, {QStringLiteral("models"), models}};
}

void AgentController::loadAgentModels(const QString &agent)
{
    const std::string key = agent.toStdString();
    if (!m_threads || !agentFound(key))
        return;
    AgentModelList &list = m_agentModels[key];
    if (list.asked)
        return;
    list.asked = list.loading = true;
    list.failure.reset();
    ++m_agentModelsRevision;
    emit agentModelsChanged();
    m_threads->listAgentModels(key, [this, key](AgentThreads::AgentModels models) {
        AgentModelList &done = m_agentModels[key];
        done.loading = false;
        if (models) {
            done.models.clear();
            for (const AgentThreads::AgentModel &m : *models)
                done.models.emplace_back(qs(m.id), qs(m.name));
            saveAgentModels();
        } else {
            done.failure = failureText(models.error());
        }
        ++m_agentModelsRevision;
        emit agentModelsChanged();
        emit threadChanged();
    });
}

void AgentController::retryAgentModels(const QString &agent)
{
    if (const auto it = m_agentModels.find(agent.toStdString()); it != m_agentModels.end() && !it->second.loading)
        it->second.asked = false;
    loadAgentModels(agent);
}

bool AgentController::agentModelsLoading() const
{
    return std::ranges::any_of(m_agentModels, [](const auto &entry) { return entry.second.loading; });
}

QVariantList AgentController::pickerItems(const QString &current, const QString &filter) const
{
    ModelPickerRequest request{.recent = m_wiring.settings.list(kRecentModelsSetting),
                               .current = current,
                               .filter = filter,
                               .settingsRow = true};
    const auto agentGroup = [&](const QString &key, const QString &name, const ai::ModelRef &ref) {
        ModelPickerGroup group{.name = name, .key = key};
        group.agentDefault = ModelPickerModel{modelValue(ref), name, {}, name};
        if (key == QLatin1String("codex") && m_wiring.codexSignedOut && m_wiring.codexSignedOut()) {
            group.blockedBy = QCoreApplication::translate("HikariSub.Agent", "Sign in with %1…").arg(QStringLiteral("ChatGPT"));
            group.blockedRow = QStringLiteral("ai.agent.") + key;
        }
        if (const auto it = m_agentModels.find(key.toStdString()); it != m_agentModels.end()) {
            for (const auto &[id, text] : it->second.models)
                group.models.push_back({modelValue({ref.providerId, id.toStdString()}), text, id,
                                        name + QStringLiteral(" · ") + text});
            group.loading = it->second.loading;
            group.failure = it->second.failure;
        }
        request.groups.push_back(std::move(group));
    };
    for (const AgentModel &agent : kAgentModels)
        if (m_wiring.ai.offersAgent(QString::fromLatin1(agent.program)))
            agentGroup(QString::fromLatin1(agent.program), agent.text(), agent.ref());
    for (const AiFeatures::AcpAgent &acp : m_wiring.ai.acpAgents())
        agentGroup(QStringLiteral("acp:") + acp.id, acp.name, acpRef(acp));
    if (const ai::Providers *providers = m_wiring.ai.providers())
        for (const ai::Provider &p : providers->config().providers) {
            ModelPickerGroup group{.name = qs(p.name), .key = qs(p.id)};
            if (p.needsKey && m_wiring.lacksKey && m_wiring.lacksKey(group.key)) {
                group.blockedBy = (p.preset == ai::Preset::OpenRouter
                                       ? QCoreApplication::translate("HikariSub.Agent", "Sign in with %1…")
                                       : QCoreApplication::translate("HikariSub.Agent", "Add a key for %1…"))
                                      .arg(group.name);
                group.blockedRow = QStringLiteral("ai.provider.") + group.key;
            }
            for (const ai::Model &m : p.models)
                group.models.push_back({modelValue({p.id, m.id}), qs(m.name.empty() ? m.id : m.name), qs(m.id), group.name});
            request.groups.push_back(std::move(group));
        }
    return modelPickerItems(request);
}

void AgentController::saveAgentModels()
{
    QStringList out;
    for (const auto &[agent, list] : m_agentModels) {
        if (list.models.empty())
            continue;
        QJsonArray models;
        for (const auto &[id, name] : list.models)
            models.append(QJsonObject{{QStringLiteral("id"), id}, {QStringLiteral("name"), name}});
        out << QString::fromUtf8(QJsonDocument(QJsonObject{{QStringLiteral("agent"), qs(agent)}, {QStringLiteral("models"), models}})
                                     .toJson(QJsonDocument::Compact));
    }
    m_wiring.settings.set(kAgentModelsSetting, out);
}

std::optional<ai::ModelRef> AgentController::defaultRef() const
{
    const ai::Providers *providers = m_wiring.ai.providers();
    if (const auto chat = providers ? providers->config().modelFor(ai::Role::Chat) : std::nullopt)
        return chat;
    return foundAgent();
}

QString AgentController::defaultModelText() const
{
    const auto ref = defaultRef();
    return ref ? modelTextOf(*ref) : QString();
}

QString AgentController::defaultModel() const
{
    const auto ref = defaultRef();
    return ref ? modelValue(*ref) : QString();
}

void AgentController::fallBackToAnAgent(const std::string &thread)
{
    const AgentThread *t = m_threads->thread(thread);
    if (!t || m_threads->modelOf(*t))
        return;
    if (const auto agent = foundAgent())
        m_threads->setModel(thread, *agent);
}

bool AgentController::running() const
{
    if (!m_threads)
        return false;
    const auto all = m_threads->threads();
    return std::ranges::any_of(all, [&](const AgentThread *t) { return m_threads->running(t->id); });
}

QVariantList AgentController::threads() const
{
    QVariantList out;
    if (!m_threads)
        return out;
    const ai::Providers *providers = m_wiring.ai.providers();
    const QDate today = QDate::currentDate();
    const std::string project = m_wiring.project ? m_wiring.project().toStdString() : std::string();
    std::vector<const AgentThread *> listed = m_threads->threads();
    std::ranges::stable_partition(listed, [&](const AgentThread *t) { return !project.empty() && t->project == project; });
    for (const AgentThread *t : listed) {
        QString model;
        if (const auto ref = m_threads->modelOf(*t); ref && providers)
            if (const ai::Model *m = modelIn(providers->config(), *ref))
                model = qs(m->name.empty() ? m->id : m->name);
        QStringList files;
        for (const std::string &f : t->files)
            files << qs(f);
        QString state;
        if (m_threads->running(t->id))
            state = QStringLiteral("running");
        else if (t->cap > 0 && t->cost >= t->cap)
            state = QStringLiteral("cap");
        else if (t->mode == AgentMode::FullAccess)
            state = QStringLiteral("full");
        out.push_back(QVariantMap{{QStringLiteral("id"), qs(t->id)},
                                  {QStringLiteral("title"), qs(t->title)},
                                  {QStringLiteral("files"), files.join(QStringLiteral(", "))},
                                  {QStringLiteral("model"), model},
                                  {QStringLiteral("cost"), t->cost},
                                  {QStringLiteral("costUnknown"), t->costUnknown},
                                  {QStringLiteral("state"), state},
                                  {QStringLiteral("day"), !project.empty() && t->project == project
                                                              ? QStringLiteral("project")
                                                              : dayOf(t->updated, today)}});
    }
    return out;
}

QVariantMap AgentController::thread() const
{
    const AgentThread *t = m_threads && !m_current.empty() ? m_threads->thread(m_current) : nullptr;
    if (!t)
        return {};
    const ai::Providers *providers = m_wiring.ai.providers();
    QString model;
    QString modelText;
    qint64 window = 0;
    if (const auto ref = m_threads->modelOf(*t)) {
        model = modelValue(*ref);
        modelText = modelTextOf(*ref);
        if (const ai::Model *m = providers ? modelIn(providers->config(), *ref) : nullptr)
            window = m->contextTokens.value_or(0);
    }
    QVariantList attached;
    if (const auto it = m_attached.find(m_current); it != m_attached.end())
        for (const application::DocumentId d : it->second)
            if (const std::string *title = m_wiring.workspace.title(d))
                attached.push_back(QVariantMap{{QStringLiteral("id"), qulonglong(d.value)}, {QStringLiteral("title"), qs(*title)}});
    QVariantMap child;
    if (t->task) {
        const AgentThread *parent = m_threads->thread(t->task->parent);
        QVariantList lines;
        for (const std::int64_t id : t->task->lines)
            lines.push_back(qlonglong(id));
        child = {{QStringLiteral("parent"), qs(t->task->parent)},
                 {QStringLiteral("parentTitle"), parent ? qs(parent->title) : QString()},
                 {QStringLiteral("target"), qs(t->task->target)},
                 {QStringLiteral("status"), qs(std::string(backends::ai::taskStatusId(t->task->status)))},
                 {QStringLiteral("document"), qs(t->task->documentTitle)},
                 {QStringLiteral("lines"), lines}};
    }
    return {{QStringLiteral("id"), qs(t->id)},
            {QStringLiteral("child"), child},
            {QStringLiteral("title"), qs(t->title)},
            {QStringLiteral("mode"), qs(std::string(backends::ai::agentModeId(t->mode)))},
            {QStringLiteral("running"), m_threads->running(t->id)},
            {QStringLiteral("compacting"), m_threads->compacting(t->id)},
            {QStringLiteral("external"), m_threads->modelOf(*t) && backends::ai::externalAgentOf(*m_threads->modelOf(*t))},
            {QStringLiteral("queued"), qs(m_threads->queued(t->id))},
            {QStringLiteral("cost"), t->cost},
            {QStringLiteral("cap"), t->cap},
            {QStringLiteral("costUnknown"), t->costUnknown},
            {QStringLiteral("contextTokens"), qint64(t->contextTokens)},
            {QStringLiteral("contextWindow"), window},
            {QStringLiteral("compactWindow"),
             qint64(backends::ai::contextWindowOf(providers ? &providers->config() : nullptr,
                                                  m_threads->modelOf(*t).value_or(ai::ModelRef{})))},
            {QStringLiteral("model"), model},
            {QStringLiteral("modelText"), modelText},
            {QStringLiteral("attached"), attached},
            {QStringLiteral("projectInstructions"), !projectInstructionsFile(*t).isEmpty()}};
}

QString AgentController::projectInstructionsFile(const AgentThread &thread) const
{
    if (thread.project.empty())
        return {};
    const QFileInfo file(QDir(qs(thread.project)).filePath(QStringLiteral("AGENTS.md")));
    return file.isFile() && file.size() > 0 ? file.absoluteFilePath() : QString();
}

void AgentController::openProjectInstructions() const
{
    const AgentThread *t = m_threads && !m_current.empty() ? m_threads->thread(m_current) : nullptr;
    if (const QString file = t ? projectInstructionsFile(*t) : QString(); !file.isEmpty())
        backends::desktop::openUrl(QUrl::fromLocalFile(file));
}

void AgentController::projectChanged()
{
    emit threadsChanged();
    emit threadChanged();
}

QVariantList AgentController::models() const
{
    QVariantList out;
    for (const AgentModel &agent : kAgentModels)
        if (m_wiring.ai.offersAgent(QString::fromLatin1(agent.program)))
            out.push_back(QVariantMap{{QStringLiteral("value"), modelValue(agent.ref())},
                                      {QStringLiteral("text"), agent.text()},
                                      {QStringLiteral("provider"), QString()},
                                      {QStringLiteral("agent"), QString::fromLatin1(agent.program)}});
    for (const AiFeatures::AcpAgent &acp : m_wiring.ai.acpAgents())
        out.push_back(QVariantMap{{QStringLiteral("value"), modelValue(acpRef(acp))},
                                  {QStringLiteral("text"), acp.name},
                                  {QStringLiteral("provider"), QString()},
                                  {QStringLiteral("agent"), QStringLiteral("acp:") + acp.id}});
    const ai::Providers *providers = m_wiring.ai.providers();
    if (!providers)
        return out;
    for (const ai::Provider &p : providers->config().providers)
        for (const ai::Model &m : p.models)
            out.push_back(QVariantMap{{QStringLiteral("value"), modelValue({p.id, m.id})},
                                      {QStringLiteral("text"), qs(m.name.empty() ? m.id : m.name)},
                                      {QStringLiteral("provider"), qs(p.name)}});
    return out;
}

QVariantList AgentController::attachable() const
{
    QVariantList out;
    const auto target = m_wiring.workspace.editingTarget();
    for (const application::DocumentId d : m_wiring.workspace.allTabs())
        if (d != target)
            if (const std::string *title = m_wiring.workspace.title(d))
                out.push_back(QVariantMap{{QStringLiteral("id"), qulonglong(d.value)}, {QStringLiteral("title"), qs(*title)}});
    return out;
}

QString AgentController::activeTitle() const
{
    const auto target = m_wiring.workspace.editingTarget();
    const std::string *title = target ? m_wiring.workspace.title(*target) : nullptr;
    return title ? qs(*title) : QString();
}

bool AgentController::costMeter() const
{
    return m_wiring.settings.boolean(kCostMeterSetting);
}

bool AgentController::autoCompact() const
{
    return m_wiring.settings.boolean(kAutoCompactSetting);
}

void AgentController::compact(const QString &instruction)
{
    if (m_threads && !m_current.empty())
        m_threads->compact(m_current, instruction.trimmed().toStdString());
}

void AgentController::newThreadFromSummary()
{
    if (m_threads && !m_current.empty())
        m_threads->newThreadFromSummary(m_current);
}

bool AgentController::fullAccessWarned() const
{
    return m_wiring.settings.boolean(kFullAccessWarnedSetting);
}

double AgentController::spentToday() const
{
    return m_threads ? m_threads->spentToday() : 0.0;
}

void AgentController::spend(double dollars)
{
    if (!m_store || dollars <= 0)
        return;
    m_store->spend(QDate::currentDate(), dollars);
    emit threadChanged();
}

double AgentController::dailyCap() const
{
    return static_cast<double>(m_wiring.settings.integer64(kDailyCapSetting)) / 100.0;
}

double AgentController::threadCap() const
{
    return static_cast<double>(m_wiring.settings.integer64(kThreadCapSetting)) / 100.0;
}

void AgentController::newThread()
{
    if (!m_threads)
        return;
    const std::string id = m_threads->create();
    fallBackToAnAgent(id);
    select(id);
}

void AgentController::open(const QString &id)
{
    if (m_threads && m_threads->thread(id.toStdString()))
        select(id.toStdString());
}

void AgentController::rename(const QString &id, const QString &title)
{
    if (m_threads && !title.trimmed().isEmpty())
        m_threads->rename(id.toStdString(), title.trimmed().toStdString());
}

void AgentController::remove(const QString &id)
{
    if (!m_threads)
        return;
    m_attached.erase(id.toStdString());
    m_threads->remove(id.toStdString());
}

QString AgentController::citedText(const QVariantMap &item, const QColor &chip, const QColor &ink) const
{
    return ui::citedAnswerHtml(item.value(QStringLiteral("text")).toString(),
                               item.value(QStringLiteral("citations")).toList(), chip, ink);
}

QString AgentController::siteOf(const QString &url) const
{
    return ui::siteOf(url);
}

bool AgentController::openLink(const QString &url) const
{
    const QUrl target(url, QUrl::StrictMode);
    if (!target.isValid() || (target.scheme() != QLatin1String("https") && target.scheme() != QLatin1String("http")) ||
        target.host().isEmpty() || !target.userInfo().isEmpty())
        return false;
    return backends::desktop::openUrl(target);
}

QVariantMap AgentController::suggestions(const QString &html) const
{
    return ui::searchSuggestionsView(html.toStdString());
}

QString AgentController::markdown(const QString &id) const
{
    const AgentThread *t = m_threads ? m_threads->thread(id.toStdString()) : nullptr;
    if (!t)
        return {};
    QString out = QStringLiteral("# ") + qs(t->title) + QStringLiteral("\n\n");
    for (const Json &item : t->items.asArray()) {
        const std::string kind = at(item, "kind");
        if (kind == "user")
            out += QStringLiteral("**You:** ") + qs(at(item, "text")) + QStringLiteral("\n\n");
        else if (kind == "text") {
            out += qs(at(item, "text")) + QStringLiteral("\n\n");
            if (const Json *citations = item.find("citations"); citations && citations->isArray())
                for (const Json &c : citations->asArray())
                    out += QStringLiteral("[%1] [%2](%3)\n").arg(QString::number(c.find("index") ? c.find("index")->asNumber() : 0),
                                                              qs(at(c, "title")), qs(at(c, "url")));
            if (item.find("citations"))
                out += QLatin1Char('\n');
        }
        else if (kind == "change")
            out += QStringLiteral("- ") + qs(at(item, "name")) + QStringLiteral(" (") + qs(at(item, "title")) +
                   QStringLiteral(")\n\n");
    }
    return out;
}

bool AgentController::exportMarkdown(const QString &id, const QUrl &file) const
{
    const QString text = markdown(id);
    if (text.isEmpty() || !file.isLocalFile())
        return false;
    QSaveFile out(file.toLocalFile());
    if (!out.open(QIODevice::WriteOnly))
        return false;
    out.write(text.toUtf8());
    return out.commit();
}

void AgentController::send(const QString &text)
{
    const QString trimmed = text.trimmed();
    if (!m_threads || trimmed.isEmpty())
        return;
    if (m_current.empty() || !m_threads->thread(m_current))
        newThread();
    fallBackToAnAgent(m_current);
    m_threads->setAttached(m_current, m_attached[m_current]);
    m_threads->send(m_current, trimmed.toStdString());
}

void AgentController::stop()
{
    if (m_threads)
        m_threads->stop(m_current);
}

void AgentController::steer()
{
    if (m_threads)
        m_threads->steer(m_current);
}

void AgentController::setQueued(const QString &text)
{
    if (m_threads)
        m_threads->setQueued(m_current, text.toStdString());
}

void AgentController::retry()
{
    if (m_threads)
        m_threads->retry(m_current);
}

void AgentController::raiseCap()
{
    if (m_threads)
        m_threads->raiseCap(m_current);
}

void AgentController::setMode(const QString &mode)
{
    if (const auto m = backends::ai::agentModeFromId(mode.toStdString()); m && m_threads)
        m_threads->setMode(m_current, *m);
}

void AgentController::setModel(const QString &value)
{
    const auto parts = value.split(QLatin1Char('\t'));
    if (!m_threads || parts.size() != 2)
        return;
    m_threads->setModel(m_current, {parts[0].toStdString(), parts[1].toStdString()});
    QStringList recent = m_wiring.settings.list(kRecentModelsSetting);
    recent.removeAll(value);
    recent.prepend(value);
    m_wiring.settings.set(kRecentModelsSetting, recent.mid(0, kRecentModels));
}

void AgentController::openScript(const QString &file)
{
    if (m_wiring.scripts && m_wiring.automation && !file.isEmpty() && QFileInfo(file).fileName() == file)
        m_wiring.automation->editScript(QDir(m_wiring.scripts->folder()).filePath(file));
}

bool AgentController::forceStopScript()
{
    return m_wiring.automation && m_wiring.automation->forceStopRun();
}

void AgentController::answer(qulonglong ask, const QString &answer, const QString &message)
{
    if (!m_threads)
        return;
    const AgentThreads::Answer a = answer == QLatin1String("allowInThread") ? AgentThreads::Answer::AllowInThread
                                   : answer == QLatin1String("deny") || answer == QLatin1String("decline")
                                       ? AgentThreads::Answer::Deny
                                   : answer == QLatin1String("askAgain") ? AgentThreads::Answer::AskAgain
                                                                         : AgentThreads::Answer::AllowOnce;
    m_threads->answer(ask, a, message.trimmed().toStdString());
}

void AgentController::attach(qulonglong document)
{
    auto &attached = m_attached[m_current];
    const application::DocumentId d{document};
    if (std::ranges::find(attached, d) == attached.end() && m_wiring.workspace.title(d))
        attached.push_back(d);
    emit threadChanged();
}

void AgentController::selectLine(qulonglong document, qulonglong line)
{
    const api::Json params = api::Json::object({{"document", static_cast<std::int64_t>(document)},
                                                {"selected", api::Json::array({api::Json(static_cast<std::int64_t>(line))})}});
    m_wiring.api.call(api::Caller{"agent-panel", "Agent panel", true}, "selection.set", params, [](const api::Result &) {});
}

void AgentController::detach(qulonglong document)
{
    std::erase(m_attached[m_current], application::DocumentId{document});
    emit threadChanged();
}

void AgentController::setFullAccessWarned()
{
    m_wiring.settings.set(kFullAccessWarnedSetting, true);
}

std::optional<std::string> AgentController::pathOf(application::DocumentId document) const
{
    const auto destination = m_wiring.files.destination(document);
    if (!destination || destination->value.empty())
        return std::nullopt;
    return destination->value;
}

std::vector<std::string> AgentController::safeFolders() const
{
    std::vector<std::string> folders;
    if (!m_wiring.userFolder.isEmpty())
        folders.push_back(m_wiring.userFolder.toStdString());
    for (const application::DocumentId d : m_wiring.workspace.allTabs())
        if (const auto path = pathOf(d))
            folders.push_back(QFileInfo(qs(*path)).absolutePath().toStdString());
    return folders;
}

}
