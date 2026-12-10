#include "hikari/app/ai_features.h"
#include "hikari/app/plugin_secrets.h"

#include "hikari/api/api.h"
#include "hikari/backends/ai_agent_broker.h"
#include "hikari/backends/ai_ca_bundle.h"
#include "hikari/backends/ai_antigravity.h"
#include "hikari/backends/ai_config_store.h"
#include "hikari/backends/ai_http_relay.h"
#include "hikari/backends/ai_mcp_clients.h"
#include "hikari/backends/ai_requests.h"
#include "hikari/backends/ai_sidecar_host.h"
#include "hikari/backends/ai_signin.h"
#include "hikari/backends/sandbox.h"
#include "settings_store.h"

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QJsonDocument>
#include <QJsonObject>
#include <QProcess>
#include <QRegularExpression>
#include <QSettings>
#include <QStandardPaths>
#include <QTimer>

#include <algorithm>
#include <cstdint>
#include <tuple>

namespace hikari::app {

namespace {

class NoConfigStore final : public application::ai::ConfigStore {
public:
    application::ai::Config load() override { return {}; }
    bool save(const application::ai::Config &) override { return false; }
};

}

bool aiAutoUpdateOffByPolicy(const QString &environment, const QString &policyFile)
{
    if (environment == QLatin1String("0"))
        return true;
#ifdef Q_OS_WIN
    const QSettings policy(QStringLiteral("HKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\HikariSub"), QSettings::NativeFormat);
    const QVariant value = policy.value(QStringLiteral("AiAutoUpdate"));
    if (value.isValid() && value.toInt() == 0)
        return true;
#endif
    QFile file(policyFile);
    if (policyFile.isEmpty() || !file.open(QIODevice::ReadOnly) || file.size() > 64 * 1024)
        return false;
    const QJsonValue member = QJsonDocument::fromJson(file.readAll()).object().value(QStringLiteral("ai_auto_update"));
    return member.isBool() && !member.toBool();
}

struct AiFeatures::Live {
    std::unique_ptr<application::ai::KeyStore> keys;
    std::unique_ptr<application::ai::ConfigStore> configs;
    std::unique_ptr<backends::ai::AiSidecarUpdater> updater;
    std::unique_ptr<application::ai::Providers> providers;
    std::unique_ptr<application::ai::SearchKeys> searchKeys;
    std::unique_ptr<backends::ai::AiRequests> requests;
    std::unique_ptr<backends::ai::HttpRelay> relay;
    std::unique_ptr<backends::ai::AiSidecarHost> host;
    std::unique_ptr<backends::ai::AgentBroker> agents;
    std::vector<std::string> acpAdded;
    std::shared_ptr<backends::ai::TokenFileLease> antigravity;
    std::unique_ptr<backends::ai::McpClients> mcp;
    std::unique_ptr<backends::ai::PluginTools> pluginTools;
    std::unique_ptr<backends::ai::AiSignIn> signIn;
    bool drafting = false;
    std::uint64_t webSearchApplied = 0;
    std::shared_ptr<bool> alive = std::make_shared<bool>(true);
    QString hostVersion;
    bool hostReady = false;
    std::deque<qint64> crashes;
    QElapsedTimer clock;
    qint64 lastActive = 0;
    QTimer checkTimer;
    QTimer pollTimer;
};

std::vector<backends::ai::McpServerEntry> pluginMcpChoices(const QStringList &rows)
{
    std::vector<backends::ai::McpServerEntry> out;
    for (const QString &row : rows) {
        const auto json = api::Json::parse(row.toStdString());
        if (!json || !json->isObject())
            continue;
        const api::Json *id = json->find("id");
        const api::Json *plugin = json->find("plugin");
        if (!id || !id->isString() || !plugin || !plugin->isString())
            continue;
        backends::ai::McpServerEntry choice;
        choice.id = id->asString();
        choice.plugin = plugin->asString();
        const api::Json *trusted = json->find("trusted");
        choice.trusted = trusted && trusted->isBool() && trusted->asBool();
        if (const api::Json *approved = json->find("approved"); approved && approved->isArray())
            for (const api::Json &tool : approved->asArray())
                if (tool.isString())
                    choice.approved.insert(tool.asString());
        out.push_back(std::move(choice));
    }
    return out;
}

QString pluginMcpChoiceRow(const backends::ai::McpServerEntry &server)
{
    api::Json approved = api::Json::array();
    for (const std::string &tool : server.approved)
        approved.push(tool);
    return QString::fromStdString(api::Json::object({{"id", server.id},
                                                     {"plugin", server.plugin},
                                                     {"trusted", server.trusted},
                                                     {"approved", std::move(approved)}})
                                      .dump());
}

namespace {

std::vector<backends::ai::McpServerEntry> mcpServersOf(const ui::SettingsStore &settings)
{
    api::Json rows = api::Json::array();
    for (const QString &row : settings.list(AiFeatures::kMcpServersSetting))
        if (auto parsed = api::Json::parse(row.toStdString()))
            rows.push(std::move(*parsed));
    return backends::ai::mcpServersFromJson(rows);
}


QString acpBroker(const QString &id)
{
    return QStringLiteral("acp:") + id;
}

}

AiFeatures::Ports AiFeatures::defaultPorts(const QString &userFolder, api::Api *api, const QString &)
{
    const QString ai = userFolder + QStringLiteral("/ai");
    const QString codexHome = ai + QStringLiteral("/agents/codex/home");
    Ports ports;
    ports.keyStore = [userFolder] { return systemKeyStore(userFolder); };
    ports.configStore = [ai, kept = !userFolder.isEmpty()]() -> std::unique_ptr<application::ai::ConfigStore> {
        if (!kept)
            return std::make_unique<NoConfigStore>();
        return std::make_unique<backends::ai::JsonConfigStore>(ai + QStringLiteral("/providers.json"));
    };
    ports.sidecarHost = [ai, api](const backends::ai::SidecarInstall &install)
        -> std::unique_ptr<backends::ai::AiSidecarHost> {
        if (!QFileInfo(install.runtime).isExecutable() || !QFileInfo(install.bundle).isFile())
            return nullptr;
        backends::ai::AiSidecarHost::Options options;
        options.program = install.runtime;
        const QString vendor = ai + QStringLiteral("/vendor");
        QDir().mkpath(vendor);
        options.arguments = {install.bundle, QStringLiteral("--vendor"), QDir::toNativeSeparators(vendor)};
        options.workingDirectory = ai + QStringLiteral("/work");
        options.sandbox = backends::sandbox::Profile{
            .name = backends::sandbox::profileName(backends::sandbox::OwnProfile::Sidecar),
            .readExecute = {QFileInfo(install.runtime).absolutePath(), QFileInfo(install.bundle).absolutePath()},
            .readWrite = {options.workingDirectory, vendor},
        };
        options.buildId = HIKARI_AI_BUILD_ID;
        return std::make_unique<backends::ai::AiSidecarHost>(std::move(options), api,
                                                             api::Caller{.id = "ai", .label = "AI", .reviewed = true, .skills = true});
    };
#ifdef HIKARI_AI_LOCAL_RUNTIME
    ports.localSidecar = backends::ai::SidecarInstall{QStringLiteral("0.0.0-dev"), QStringLiteral(HIKARI_AI_LOCAL_RUNTIME),
                                                      QStringLiteral(HIKARI_AI_LOCAL_BUNDLE), {}};
#else
    if (!userFolder.isEmpty())
        ports.sidecarUpdater = [ai] {
            return std::make_unique<backends::ai::AiSidecarUpdater>(
                ai + QStringLiteral("/sidecar"),
                backends::ai::SidecarCompat{backends::ai::kSidecarProtocolVersion, api::kApiVersion});
        };
#endif
    ports.autoUpdateOffByPolicy = [] {
        return aiAutoUpdateOffByPolicy(qEnvironmentVariable("HIKARI_AI_AUTO_UPDATE"),
                                       QStringLiteral("/etc/hikarisub/policy.json"));
    };
    ports.agents = [ai, codexHome](backends::ai::AgentBroker &broker, application::ai::KeyStore &keys) {
        const QString agents = ai + QStringLiteral("/agents");
        if (const QString claude = backends::ai::findAgentCli(QStringLiteral("claude")); !claude.isEmpty())
            broker.add("claude", backends::ai::claudeAgent(claude, QDir::homePath(), agents + QStringLiteral("/claude")));
        if (const QString codex = backends::ai::findAgentCli(QStringLiteral("codex")); !codex.isEmpty())
            if (auto spec = backends::ai::codexAgent(
                    codex, codexHome, agents + QStringLiteral("/codex/work"),
                    std::make_shared<backends::ai::CodexLease>(keys, codexHome),
                    QCoreApplication::applicationFilePath())) {
#ifdef Q_OS_WIN
                // A low-rights token can't load the native roots, so Codex reads the user's own as a file (#1193).
                if (!backends::ai::userAndMachineRoots().isEmpty())
                    backends::ai::lendRoots(*spec, agents + QStringLiteral("/codex/roots"));
#endif
                broker.add("codex", std::move(*spec));
            }
    };
    ports.agentOnPath = [](const QString &agent) { return !backends::ai::findAgentCli(agent).isEmpty(); };
    ports.filesConfined = [] { return backends::sandbox::systemCoverage(backends::sandbox::Network::Any).files; };
    ports.channelProblem = [] { return backends::ai::channelProblem(QCoreApplication::applicationFilePath()); };
    ports.lowRights = [] {
        return backends::ai::lowRightsHelperBeside(QCoreApplication::applicationFilePath()).has_value();
    };
    ports.acpCli = [](const QString &command) {
        if (QFileInfo(command).isAbsolute())
            return QFileInfo(command).isExecutable() ? command : QString();
        return backends::ai::findAgentCli(command);
    };
    ports.antigravityTokenFile = ai + QStringLiteral("/agents/antigravity/") + QLatin1String(backends::ai::kAntigravityTokenFile);
    ports.acpSpec = [ai](const AcpAgent &agent, std::shared_ptr<backends::ai::TokenFileLease> antigravity)
        -> std::optional<backends::ai::AgentSpec> {
        const QString agents = ai + QStringLiteral("/agents");
        const QString bridge = QCoreApplication::applicationFilePath();
        if (agent.id == QLatin1String(kOpenCode))
            return backends::ai::openCodeAgent(agent.program, QDir::homePath(), agents + QStringLiteral("/opencode"),
                                               bridge);
        if (agent.id == QLatin1String(kAntigravity))
            return backends::ai::antigravityAgent(agent.program, agents + QStringLiteral("/antigravity"), bridge,
                                                  std::move(antigravity));
        return backends::ai::customAcpAgent(agent.program, QProcess::splitCommand(agent.arguments),
                                            agents + QStringLiteral("/custom/") + agent.id, bridge);
    };
    ports.signIn = [codexHome](application::ai::KeyStore &keys) {
        auto signIn = std::make_unique<backends::ai::AiSignIn>(keys);
        signIn->lendsCodexTo(codexHome);
        return signIn;
    };
    ports.findAgent = [](const QString &agent, std::function<void(std::optional<backends::ai::AgentCli>, QString)> done) {
        backends::ai::probeAgentCli(agent, std::move(done));
    };
    ports.agentInstall = [](const backends::ai::AgentCli &cli) {
        return backends::ai::detectAgentInstall(cli.agent, cli.path, cli.realPath, backends::ai::currentAgentHost());
    };
    ports.agentLatest = [ai, latest = std::shared_ptr<backends::ai::AgentLatestVersions>()](
                            const backends::ai::AgentInstall &install, std::function<void(QString)> done) mutable {
        if (!latest)
            latest = std::make_shared<backends::ai::AgentLatestVersions>(ai + QStringLiteral("/agent-versions.json"));
        latest->latest(install, backends::ai::claudeUpdateChannel(QDir::homePath()), std::move(done));
    };
    ports.codexAuthPath = QDir::homePath() + QStringLiteral("/.codex/auth.json");
    ports.useCatalog = true;
    return ports;
}

void AiFeatures::settleOffDefault(ui::SettingsStore &settings, const Ports &ports)
{
    if (settings.contains(kOffSetting))
        return;
    const auto hasComponent = [&] {
        if (ports.localSidecar)
            return true;
        return ports.sidecarUpdater && ports.sidecarUpdater()->current().has_value();
    };
    const auto hasProvider = [&] { return ports.configStore && ports.configStore()->load().enabled(); };
    if (hasComponent() || hasProvider())
        settings.set(kOffSetting, false);
}

AiFeatures::AiFeatures(ui::SettingsStore &settings, Ports ports, QObject *parent)
    : QObject(parent), m_settings(settings), m_ports(std::move(ports))
{
    if (m_ports.useCatalog) {
        m_catalog = std::make_unique<backends::ai::AgentCatalog>(this);
        connect(m_catalog.get(), &backends::ai::AgentCatalog::changed, this, [this] {
            rebuildAgentCache();
            m_refusedInProjects = refusedInProjects();
            if (m_live)
                addAcpAgents();
            emit agentsChanged();
        });
    }
    connect(&m_settings, &ui::SettingsStore::changed, this, [this](const QString &id) {
        if (id == QLatin1String(kOffSetting))
            apply();
        else if (id == QLatin1String(kCachingSetting) && m_live)
            m_live->requests->setCaching(m_settings.boolean(kCachingSetting));
        else if (id == QLatin1String(kWebSearchSetting) || id == QLatin1String(kSearchServiceSetting))
            applyWebSearch();
        else if (id == QLatin1String(kCustomAgentsSetting)) {
            rebuildAgentCache();
            if (m_live) {
                addAcpAgents();
                if (m_catalog)
                    refreshAgents();
            }
        } else if ((id == QLatin1String(kMcpServersSetting) || id == QLatin1String(kPluginMcpServersSetting)) && m_live)
            m_live->mcp->setServers(mcpServers());
        else if (id == QLatin1String(kAutoUpdateSetting) && m_live) {
            emit componentsChanged();
            if (autoUpdate())
                stage();
        }
    });
    apply();
}

AiFeatures::~AiFeatures() = default;

void AiFeatures::apply()
{
    const bool wanted = !m_settings.boolean(kOffSetting);
    if (wanted == on())
        return;
    if (wanted) {
        m_live = std::make_unique<Live>();
        m_live->clock.start();
        m_live->keys = m_ports.keyStore();
        if (!m_ports.antigravityTokenFile.isEmpty())
            m_live->antigravity = std::make_shared<backends::ai::TokenFileLease>(
                *m_live->keys, backends::ai::kAntigravitySecret, m_ports.antigravityTokenFile,
                QStringLiteral("Sign in with Google for Antigravity in Settings first"));
        m_live->configs = m_ports.configStore();
        m_live->providers = std::make_unique<application::ai::Providers>(*m_live->configs, *m_live->keys);
        m_live->providers->observe([this] { emit providersChanged(); });
        m_live->requests =
            std::make_unique<backends::ai::AiRequests>(*m_live->providers, [this] { return sidecarForAction(); });
        m_live->requests->setCaching(m_settings.boolean(kCachingSetting));
        m_live->requests->setProjectKeys(m_projectKeys);
        m_live->searchKeys = std::make_unique<application::ai::SearchKeys>(*m_live->keys);
        applyWebSearch();
        m_live->mcp = std::make_unique<backends::ai::McpClients>(*m_live->keys, QDir::homePath());
        m_live->mcp->setPluginStart(m_pluginMcpStart);
        m_live->mcp->setServers(mcpServers());
        m_live->pluginTools = std::make_unique<backends::ai::PluginTools>();
        m_live->pluginTools->setRun(m_pluginToolRun);
        m_live->pluginTools->setTools(m_pluginTools);
        m_live->relay = std::make_unique<backends::ai::HttpRelay>(backends::ai::withSearchTargets(
            m_live->mcp->relayTargets(backends::ai::withRegistryTargets(m_live->requests->relayTargets())),
            *m_live->searchKeys,
            [requests = m_live->requests.get()](application::ai::SearchService service) {
                return requests->searchAccess(service);
            }));
        if (m_ports.signIn)
            m_live->signIn = m_ports.signIn(*m_live->keys);
        if (m_ports.sidecarUpdater)
            m_live->updater = m_ports.sidecarUpdater();
        startUpdates();
        if (m_catalog)
            refreshAgents();
    } else {
        m_live.reset();
    }
    emit switched(wanted);
}

std::vector<backends::ai::McpServerEntry> AiFeatures::mcpServers() const
{
    std::vector<backends::ai::McpServerEntry> out = mcpServersOf(m_settings);
    const std::vector<backends::ai::McpServerEntry> chosen = pluginMcpChoices(m_settings.list(kPluginMcpServersSetting));
    for (backends::ai::McpServerEntry server : m_pluginMcpServers)
        if (const auto choice = std::ranges::find(chosen, server.id, &backends::ai::McpServerEntry::id); choice != chosen.end()) {
            server.trusted = choice->trusted;
            server.approved = choice->approved;
            out.push_back(std::move(server));
        }
    return out;
}

void AiFeatures::setPluginMcpServers(std::vector<backends::ai::McpServerEntry> servers)
{
    if (servers == m_pluginMcpServers)
        return;
    m_pluginMcpServers = std::move(servers);
    if (m_live)
        m_live->mcp->setServers(mcpServers());
    emit pluginMcpServersChanged();
}

void AiFeatures::setPluginMcpStart(backends::ai::McpClients::PluginStart start)
{
    m_pluginMcpStart = std::move(start);
    if (m_live)
        m_live->mcp->setPluginStart(m_pluginMcpStart);
}

void AiFeatures::setPluginTools(std::vector<backends::ai::PluginToolEntry> tools)
{
    m_pluginTools = std::move(tools);
    if (m_live)
        m_live->pluginTools->setTools(m_pluginTools);
}

void AiFeatures::setPluginToolRun(backends::ai::PluginTools::Run run)
{
    m_pluginToolRun = std::move(run);
    if (m_live)
        m_live->pluginTools->setRun(m_pluginToolRun);
}

void AiFeatures::keepPluginMcpChoices(const std::set<std::string> &installed)
{
    const QStringList rows = m_settings.list(kPluginMcpServersSetting);
    QStringList kept;
    for (const QString &row : rows) {
        const auto choice = pluginMcpChoices({row});
        if (!choice.empty() && installed.contains(choice.front().plugin))
            kept << row;
    }
    if (kept != rows)
        m_settings.set(kPluginMcpServersSetting, kept);
}

backends::ai::McpClients *AiFeatures::mcpClients()
{
    return m_live ? m_live->mcp.get() : nullptr;
}

void AiFeatures::applyWebSearch()
{
    if (!m_live)
        return;
    const bool on = m_settings.boolean(kWebSearchSetting);
    const auto service = application::ai::searchServiceFromId(m_settings.text(kSearchServiceSetting).toStdString());
    const std::uint64_t applied = ++m_live->webSearchApplied;
    m_live->requests->setWebSearch(on, std::nullopt);
    if (!on || !service)
        return;
    m_live->searchKeys->read(*service, [this, alive = std::weak_ptr(m_live->alive), applied,
                                        service](std::optional<std::string> key) {
        if (alive.lock() && key && m_live->webSearchApplied == applied)
            m_live->requests->setWebSearch(true, service);
    });
}

void AiFeatures::startUpdates()
{
    backends::ai::AiSidecarUpdater *updater = m_live->updater.get();
    if (!updater)
        return;
    using backends::ai::AiSidecarUpdater;
    connect(updater, &AiSidecarUpdater::checked, this, [this] {
        const auto next = runnable();
        if (m_live->host && (!next || next->version != m_live->hostVersion))
            m_live->pollTimer.start();
        emit componentsChanged();
    });
    const auto keepChecking = [this] {
        if (!m_live->checkTimer.isActive())
            m_live->checkTimer.start();
    };
    connect(updater, &AiSidecarUpdater::downloaded, this, [this, keepChecking] {
        if (!m_live->host && !runnable()) {
            m_live->updater->switchToStaged();
            keepChecking();
        } else {
            m_live->pollTimer.start();
        }
        emit componentsChanged();
    });
    connect(updater, &AiSidecarUpdater::installed, this, [this, keepChecking] {
        keepChecking();
        emit componentsChanged();
    });
    m_live->checkTimer.setInterval(m_ports.timing.checkMs);
    connect(&m_live->checkTimer, &QTimer::timeout, this, &AiFeatures::stage);
    m_live->pollTimer.setInterval(m_ports.timing.pollMs);
    connect(&m_live->pollTimer, &QTimer::timeout, this, &AiFeatures::poll);
    if (!updater->current())
        return;
    if (autoUpdate())
        updater->switchToStaged();
    m_live->checkTimer.start();
    stage();
}

void AiFeatures::stage()
{
    if (m_live && m_live->updater && !m_live->updater->busy())
        m_live->updater->check(autoUpdate());
}

void AiFeatures::checkNow()
{
    stage();
}

void AiFeatures::updateNow()
{
    if (m_live && m_live->updater && !m_live->updater->busy())
        m_live->updater->check(true);
}

bool AiFeatures::autoUpdateOffByPolicy() const
{
    return m_ports.autoUpdateOffByPolicy && m_ports.autoUpdateOffByPolicy();
}

bool AiFeatures::autoUpdate() const
{
    return m_settings.boolean(kAutoUpdateSetting) && !autoUpdateOffByPolicy();
}

bool AiFeatures::busy() const
{
    if (m_live->host && m_live->host->outstanding() > 0)
        return true;
    for (const auto &[id, source] : m_busy)
        if (source())
            return true;
    return false;
}

void AiFeatures::poll()
{
    if (!m_live)
        return;
    if (busy()) {
        m_live->lastActive = m_live->clock.elapsed();
        return;
    }
    if (m_live->clock.elapsed() - m_live->lastActive < m_ports.timing.idleMs)
        return;
    m_live->pollTimer.stop();
    const bool switched = m_live->updater && m_live->updater->switchToStaged();
    const auto next = runnable();
    if (m_live->host && (switched || !next || next->version != m_live->hostVersion))
        replaceHost();
    emit componentsChanged();
}

void AiFeatures::replaceHost()
{
    backends::ai::AiSidecarHost *old = m_live->host.release();
    old->disconnect(this);
    old->setParent(this);
    QTimer::singleShot(0, old, [old] {
        if (old->processId() != 0)
            connect(old, &backends::ai::AiSidecarHost::finished, old, &QObject::deleteLater);
        else
            old->deleteLater();
        old->shutdown();
    });
    m_live->agents.reset();
    m_live->hostVersion.clear();
    m_live->hostReady = false;
    m_live->crashes.clear();
}

void AiFeatures::noteActivity()
{
    if (m_live)
        m_live->lastActive = m_live->clock.elapsed();
}

int AiFeatures::addBusySource(std::function<bool()> busy)
{
    const int id = m_nextBusy++;
    m_busy.emplace(id, std::move(busy));
    return id;
}

void AiFeatures::removeBusySource(int id)
{
    m_busy.erase(id);
}

std::optional<backends::ai::SidecarInstall> AiFeatures::runnable() const
{
    if (m_ports.localSidecar)
        return m_ports.localSidecar;
    return m_live && m_live->updater ? m_live->updater->current() : std::nullopt;
}

backends::ai::AiSidecarHost *AiFeatures::buildHost()
{
    if (!m_live->host && m_ports.sidecarHost) {
        if (const auto install = runnable()) {
            m_live->host = m_ports.sidecarHost(*install);
            if (m_live->host) {
                m_live->relay->attach(*m_live->host);
                m_live->agents = std::make_unique<backends::ai::AgentBroker>();
                if (m_ports.agents)
                    m_ports.agents(*m_live->agents, *m_live->keys);
                if (!refusal(QStringLiteral("codex")).isEmpty())
                    m_live->agents->remove("codex");
                addAcpAgents();
                m_live->agents->attach(*m_live->host);
                m_live->mcp->attach(*m_live->host, *m_live->agents);
                m_live->pluginTools->attach(*m_live->host);
                watchHost(m_live->host.get(), install->version);
            }
        }
    }
    return m_live->host.get();
}

void AiFeatures::watchHost(backends::ai::AiSidecarHost *host, const QString &version)
{
    using backends::ai::AiSidecarHost;
    m_live->hostVersion = version;
    m_live->hostReady = false;
    m_live->crashes.clear();
    connect(host, &AiSidecarHost::requested, this, [this] { noteActivity(); });
    connect(host, &AiSidecarHost::ready, this, [this] {
        m_live->hostReady = true;
        emit componentsChanged();
    });
    if (m_ports.localSidecar)
        return;
    connect(host, &AiSidecarHost::refused, this, [this, version] { failed(version, QStringLiteral("initialize")); });
    connect(host, &AiSidecarHost::lost, this, [this, version] {
        if (!m_live->hostReady)
            return failed(version, QStringLiteral("initialize"));
        m_live->hostReady = false;
        const qint64 now = m_live->clock.elapsed();
        m_live->crashes.push_back(now);
        while (now - m_live->crashes.front() > m_ports.timing.crashWindowMs)
            m_live->crashes.pop_front();
        if (m_live->crashes.size() >= 2)
            failed(version, QStringLiteral("crashed"));
    });
}

void AiFeatures::failed(const QString &version, const QString &reason)
{
    backends::ai::AiSidecarUpdater *updater = m_live->updater.get();
    const auto current = updater ? updater->current() : std::nullopt;
    if (!current || current->version != version || updater->previous().isEmpty())
        return;
    updater->reject(version);
    const auto now = updater->current();
    const QString to = now ? now->version : QString();
    replaceHost();
    const bool reported = m_ports.reportRollback && m_ports.reportRollback(version, reason);
    updater->setRollback(backends::ai::SidecarRollback{.version = version, .to = to, .reason = reason, .reportSent = reported});
    emit rolledBack(version, reason);
    emit componentsChanged();
}

backends::ai::AiSidecarUpdater *AiFeatures::updater() const
{
    return m_live ? m_live->updater.get() : nullptr;
}

application::ai::KeyStore *AiFeatures::keys() const
{
    return m_live ? m_live->keys.get() : nullptr;
}

application::ai::ConfigStore *AiFeatures::configs() const
{
    return m_live ? m_live->configs.get() : nullptr;
}

application::ai::Providers *AiFeatures::providers() const
{
    return m_live ? m_live->providers.get() : nullptr;
}

application::ai::SearchKeys *AiFeatures::searchKeys() const
{
    return m_live ? m_live->searchKeys.get() : nullptr;
}

void AiFeatures::setProjectKeys(
    std::function<std::optional<std::string>(const std::string &project, const std::string &providerId)> keys)
{
    m_projectKeys = std::move(keys);
    if (m_live)
        m_live->requests->setProjectKeys(m_projectKeys);
}

backends::ai::AiRequests *AiFeatures::requests() const
{
    return m_live ? m_live->requests.get() : nullptr;
}

void AiFeatures::setDrafting(bool drafting)
{
    if (m_live)
        m_live->drafting = drafting;
}

backends::ai::AiSidecarHost *AiFeatures::sidecar() const
{
    return m_live ? m_live->host.get() : nullptr;
}

QString AiFeatures::sidecarVersion() const
{
    if (!m_live)
        return {};
    if (m_live->host && m_live->hostReady && !m_live->host->info().version.empty())
        return QString::fromStdString(m_live->host->info().version);
    const auto install = runnable();
    return install ? install->version : QString();
}

QJsonObject AiFeatures::versionProperties() const
{
    const auto install = runnable();
    if (!m_live || !install)
        return {};
    QJsonObject properties{{QStringLiteral("ai_component_version"), sidecarVersion()}};
    for (const auto &[package, property] : {std::pair{"bun", "ai_runtime_version"},
                                            std::pair{"@anthropic-ai/sdk", "ai_anthropic_version"},
                                            std::pair{"openai", "ai_openai_version"},
                                            std::pair{"@google/genai", "ai_google_version"}})
        if (const auto it = install->packages.find(QLatin1String(package)); it != install->packages.end())
            properties.insert(QLatin1String(property), it->second);
    return properties;
}

std::size_t AiFeatures::agentSessions(const std::string &agent) const
{
    return m_live && m_live->agents ? m_live->agents->running(agent) : 0;
}

QStringList AiFeatures::allDiscoveryCommands() const
{
    QStringList out{QStringLiteral("claude"), QStringLiteral("codex"), QStringLiteral("opencode"), QStringLiteral("agy")};
    for (const AcpAgent &custom : parseCustomAgentSpecs())
        if (!out.contains(custom.command))
            out << custom.command;
    return out;
}

std::vector<AiFeatures::AcpAgent> AiFeatures::parseCustomAgentSpecs() const
{
    std::vector<AcpAgent> out;
    static const QRegularExpression safeId(QStringLiteral("^custom-[0-9a-z]{1,32}$"));
    for (const QString &entry : m_settings.list(kCustomAgentsSetting)) {
        const QJsonObject o = QJsonDocument::fromJson(entry.toUtf8()).object();
        AcpAgent agent{.id = o.value(QLatin1String("id")).toString(),
                       .name = o.value(QLatin1String("name")).toString(),
                       .command = o.value(QLatin1String("command")).toString(),
                       .arguments = o.value(QLatin1String("arguments")).toString()};
        if (!safeId.match(agent.id).hasMatch() || agent.command.isEmpty())
            continue;
        out.push_back(std::move(agent));
    }
    return out;
}

void AiFeatures::ensureAgentCache() const
{
    if (m_agentCacheValid)
        return;
    if (m_catalog && !m_catalogRequested) {
        m_catalogRequested = true;
        m_catalog->refresh(allDiscoveryCommands());
    }
    rebuildAgentCache();
}

void AiFeatures::rebuildAgentCache() const
{
    m_agentFoundCache.clear();
    m_realPathCache.clear();
    m_customAgentsCache = parseCustomAgentSpecs();
    m_acpAgentsCache.clear();

    if (m_catalog) {
        if (m_ports.agentOnPath) {
            for (const QString &name : {QStringLiteral("claude"), QStringLiteral("codex")})
                m_agentFoundCache.emplace(name, !m_catalog->path(name).isEmpty());
        }
        if (m_ports.acpCli) {
            for (const auto &[id, name, cli] :
                 {std::tuple{kOpenCode, "OpenCode", "opencode"}, std::tuple{kAntigravity, "Antigravity", "agy"}}) {
                const QString command = QLatin1String(cli);
                if (const auto found = m_catalog->entry(command); found && !found->path.isEmpty()) {
                    if (!found->realPath.isEmpty())
                        m_realPathCache.emplace(found->path, found->realPath);
                    m_acpAgentsCache.push_back(
                        {.id = QLatin1String(id), .name = QLatin1String(name), .command = command, .program = found->path});
                }
            }
            for (AcpAgent &agent : m_customAgentsCache) {
                if (const auto found = m_catalog->entry(agent.command); found && !found->path.isEmpty()) {
                    agent.program = found->path;
                    if (!found->realPath.isEmpty())
                        m_realPathCache.emplace(found->path, found->realPath);
                    m_acpAgentsCache.push_back(agent);
                }
            }
        }
    } else {
        if (m_ports.acpCli) {
            for (const auto &[id, name, cli] :
                 {std::tuple{kOpenCode, "OpenCode", "opencode"}, std::tuple{kAntigravity, "Antigravity", "agy"}})
                if (const QString program = m_ports.acpCli(QLatin1String(cli)); !program.isEmpty())
                    m_acpAgentsCache.push_back({.id = QLatin1String(id),
                                                .name = QLatin1String(name),
                                                .command = QLatin1String(cli),
                                                .program = program});
            for (AcpAgent &agent : m_customAgentsCache) {
                agent.program = m_ports.acpCli(agent.command);
                if (!agent.program.isEmpty())
                    m_acpAgentsCache.push_back(agent);
            }
        }
    }
    std::erase_if(m_acpAgentsCache, [this](const AcpAgent &agent) { return !acpRefusal(agent.program).isEmpty(); });
    m_agentCacheValid = true;
}

void AiFeatures::refreshProjectRootsCache()
{
    m_canonicalProjectRoots.clear();
    if (!m_projectRoots)
        return;
    for (const QString &root : m_projectRoots()) {
        const QString folder = backends::ai::canonicalAgentPath(root);
        if (!folder.isEmpty())
            m_canonicalProjectRoots << folder;
    }
}

bool AiFeatures::agentFound(const QString &agent) const
{
    if (!m_ports.agentOnPath)
        return false;
    ensureAgentCache();
    if (const auto it = m_agentFoundCache.find(agent); it != m_agentFoundCache.end())
        return it->second;
    if (m_catalog)
        return false;
    const bool found = m_ports.agentOnPath(agent);
    m_agentFoundCache.emplace(agent, found);
    return found;
}

void AiFeatures::refreshAgents()
{
    if (m_catalog) {
        m_catalogRequested = true;
        m_catalog->refresh(allDiscoveryCommands());
        return;
    }
    const auto previousFound = m_agentFoundCache;
    const auto previousAcp = m_acpAgentsCache;
    rebuildAgentCache();
    if (m_ports.agentOnPath)
        for (const auto &[name, _] : previousFound)
            m_agentFoundCache.emplace(name, m_ports.agentOnPath(name));
    m_refusedInProjects = refusedInProjects();
    if (m_live)
        addAcpAgents();
    if (m_agentFoundCache != previousFound || m_acpAgentsCache != previousAcp)
        emit agentsChanged();
}

const std::vector<AiFeatures::AcpAgent> &AiFeatures::customAgents() const
{
    ensureAgentCache();
    return m_customAgentsCache;
}

void AiFeatures::setCustomAgents(const std::vector<AcpAgent> &agents)
{
    QStringList entries;
    for (const AcpAgent &agent : agents)
        entries << QString::fromUtf8(QJsonDocument(QJsonObject{{QStringLiteral("id"), agent.id},
                                                               {QStringLiteral("name"), agent.name},
                                                               {QStringLiteral("command"), agent.command},
                                                               {QStringLiteral("arguments"), agent.arguments}})
                                         .toJson(QJsonDocument::Compact));
    m_settings.set(kCustomAgentsSetting, entries);
    rebuildAgentCache();
    m_refusedInProjects = refusedInProjects();
}

const std::vector<AiFeatures::AcpAgent> &AiFeatures::acpAgents() const
{
    ensureAgentCache();
    return m_acpAgentsCache;
}

void AiFeatures::setProjectRoots(std::function<QStringList()> roots)
{
    m_projectRoots = std::move(roots);
    refreshProjectRootsCache();
    rebuildAgentCache();
    m_refusedInProjects = refusedInProjects();
}

QStringList AiFeatures::refusedInProjects() const
{
    QStringList ids;
    for (const AcpAgent &custom : customAgents())
        if (!custom.program.isEmpty() && acpRefusal(custom.program) == QLatin1String("project"))
            ids << custom.id;
    return ids;
}

void AiFeatures::projectsChanged()
{
    refreshProjectRootsCache();
    rebuildAgentCache();
    QStringList refused = refusedInProjects();
    if (refused == m_refusedInProjects)
        return;
    m_refusedInProjects = std::move(refused);
    if (m_live)
        addAcpAgents();
    emit agentsChanged();
}

bool AiFeatures::confinesFiles() const
{
    return !m_ports.filesConfined || m_ports.filesConfined();
}

bool AiFeatures::channelOpens() const
{
    if (!m_channelOpens)
        m_channelOpens = !m_ports.channelProblem || m_ports.channelProblem().isEmpty();
    return *m_channelOpens;
}

bool AiFeatures::runsWithLowRights(const QString &agent) const
{
    return agent != QLatin1String("claude") && m_ports.lowRights && m_ports.lowRights();
}

QString AiFeatures::refusal(const QString &agent) const
{
    if (agent == QLatin1String("claude"))
        return {};
    if (!confinesFiles())
        return QStringLiteral("sandbox");
    return channelOpens() ? QString() : QStringLiteral("channel");
}

QString AiFeatures::agentRefusal(const QString &agent) const
{
    if (!agent.startsWith(QLatin1String("acp:")))
        return refusal(agent);
    const QString id = agent.mid(4);
    for (const AcpAgent &custom : customAgents())
        if (custom.id == id)
            return custom.program.isEmpty() ? QString() : acpRefusal(custom.program);
    return refusal(id);
}

QString AiFeatures::acpRefusal(const QString &program) const
{
    if (!confinesFiles())
        return QStringLiteral("sandbox");
    if (!channelOpens())
        return QStringLiteral("channel");
    if (m_canonicalProjectRoots.isEmpty())
        return {};
    QString real;
    if (const auto it = m_realPathCache.find(program); it != m_realPathCache.end()) {
        real = it->second;
    } else {
        real = backends::ai::canonicalAgentPath(program);
        m_realPathCache.emplace(program, real);
    }
    if (real.isEmpty())
        return {};
    for (const QString &folder : m_canonicalProjectRoots)
        if (real.startsWith(folder + QLatin1Char('/')))
            return QStringLiteral("project");
    return {};
}

void AiFeatures::addAcpAgents()
{
    if (!m_live->agents)
        return;
    for (const std::string &added : m_live->acpAdded)
        m_live->agents->remove(added);
    m_live->acpAdded.clear();
    if (!m_ports.acpSpec)
        return;
    for (const AcpAgent &agent : acpAgents())
        if (auto spec = m_ports.acpSpec(agent, m_live->antigravity)) {
            m_live->acpAdded.push_back(acpBroker(agent.id).toStdString());
            m_live->agents->add(m_live->acpAdded.back(), std::move(*spec));
        }
}

std::unique_ptr<backends::ai::AntigravitySignIn> AiFeatures::antigravitySignIn()
{
    if (!m_live || !m_live->antigravity || !m_ports.acpSpec)
        return nullptr;
    const std::vector<AcpAgent> agents = acpAgents();
    const auto agy = std::ranges::find(agents, QLatin1String(kAntigravity), &AcpAgent::id);
    if (agy == agents.end())
        return nullptr;
    std::optional<backends::ai::AgentSpec> spec = m_ports.acpSpec(*agy, nullptr);
    if (!spec)
        return nullptr;
    return std::make_unique<backends::ai::AntigravitySignIn>(std::move(*spec), m_live->antigravity);
}

backends::ai::AiSignIn *AiFeatures::signIn() const
{
    return m_live ? m_live->signIn.get() : nullptr;
}

void AiFeatures::endAgent(const QString &agent)
{
    emit agentEnding(agent);
    if (m_live && m_live->agents)
        m_live->agents->killAgent(agent.toStdString());
}

bool AiFeatures::sandboxed() const
{
    if (const backends::ai::AiSidecarHost *host = sidecar())
        return host->sandboxCoverage().complete();
    return backends::sandbox::systemCoverage(backends::sandbox::Network::None).complete();
}

backends::ai::AiSidecarHost *AiFeatures::sidecarForMcp()
{
    return m_live ? buildHost() : nullptr;
}

backends::ai::AiSidecarHost *AiFeatures::sidecarForAction()
{
    if (!m_live)
        return nullptr;
    if (!m_live->host && !(m_live->providers->enabled() || m_live->drafting))
        return nullptr;
    return buildHost();
}

}
