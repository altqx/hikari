#include "hikari/app/application.h"

#include "hikari/app/font_catalogs_controller.h"
#include "hikari/app/style_manager_controller.h"
#include "hikari/application/project.h"
#include "log_controller.h"
#include "plugin_variant.h"
#include "project_file.h"

#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QQmlEngine>
#include <QQuickWindow>
#include <QSaveFile>

#include <algorithm>
#include <filesystem>
#include <iterator>
#include <string>
#include <vector>

namespace hikari::app {

namespace {

QString projectCredentialNotice(const std::string &id)
{
    return QCoreApplication::translate("HikariSub.Project",
                                       "%1 in project.toml looks like a credential, so it is ignored. Keys go in this "
                                       "Project’s credentials file (.hikari/credentials.toml) or this machine’s "
                                       "environment, never in project.toml.")
        .arg(QString::fromStdString(id));
}

}

std::optional<int> Application::openWindowBeside(int shellWindow)
{
    QQuickWindow *from = shellQuickWindow(shellWindow);
    QQmlEngine *engine = from ? qmlEngine(from) : nullptr;
    if (!engine)
        return std::nullopt;
    return openShellWindow(*engine, [](QQuickWindow &window) {
        window.raise();
        window.requestActivate();
    });
}

bool Application::projectTrusted(const QString &root) const
{
#ifdef _WIN32
    constexpr bool windows = true;
#else
    constexpr bool windows = false;
#endif
    std::vector<std::string> trusted;
    for (const QString &folder : m_settings->list("trust.folders"))
        trusted.push_back(QDir::toNativeSeparators(folder).toStdString());
    return application::folderTrusted(root.toStdString(), trusted, windows);
}

application::Settings &Application::windowSettings(int shellWindow)
{
    return views(shellWindow).settings->settings();
}

const application::Settings &Application::windowSettings(int shellWindow) const
{
    return views(shellWindow).settings->settings();
}

application::AiReview::Disk Application::reviewDisk()
{
    const auto path = [](const std::string &p) { return QString::fromStdString(p); };
    return {[path](const std::string &p) -> std::optional<std::string> {
                QFile file(path(p));
                if (!file.open(QIODevice::ReadOnly))
                    return std::nullopt;
                return file.readAll().toStdString();
            },
            [path](const std::string &p, std::string_view bytes) {
                QSaveFile file(path(p));
                return QDir().mkpath(QFileInfo(path(p)).absolutePath()) && file.open(QIODevice::WriteOnly) &&
                       file.write(bytes.data(), qint64(bytes.size())) == qint64(bytes.size()) && file.commit();
            },
            [path](const std::string &p) { return QFile::remove(path(p)); }};
}

std::vector<std::string> Application::projectAiExclude(const std::string &root)
{
    const ui::ProjectFile file(QString::fromStdString(root));
    const auto value = file.read(*application::findSetting("ai.exclude"));
    const auto *globs = value ? std::get_if<std::vector<std::string>>(&*value) : nullptr;
    return globs ? *globs : std::vector<std::string>();
}

std::optional<api::ProjectState> Application::activeProject() const
{
    const QString root = m_projects ? m_projects->root(m_workspace.activeWindow()) : QString();
    if (root.isEmpty())
        return std::nullopt;
    return api::ProjectState{m_projects->name(m_workspace.activeWindow()).toStdString(), root.toStdString(),
                             projectTrusted(root)};
}

void Application::applyWindowProject(int shellWindow)
{
    if (shellWindow != 0 && !m_shellWindows.contains(shellWindow)) {
        m_projectFonts.erase(shellWindow);
        projectScriptsAndPluginsChanged();
        return;
    }
    auto &v = views(shellWindow);
    const QString root = m_projects->root(shellWindow);
    v.settings->setProject(root, !root.isEmpty() && projectTrusted(root));
    if (v.nodeEffects)
        v.nodeEffects->setProjectFolder(std::filesystem::path(root.toStdU16String()));
    projectScriptsAndPluginsChanged();
    if (const auto *project = v.settings->project()) {
        const QString title = QCoreApplication::translate("HikariSub.Project", "Project settings");
        for (const auto &problem : project->problems())
            m_log->notice(ui::LogController::Warning, title,
                          problem.keptAs.empty()
                              ? QCoreApplication::translate("HikariSub.Project",
                                                            "%1 could not be read, so its settings don’t apply.")
                                    .arg(QString::fromStdString(application::displayPath(problem.file)))
                              : QCoreApplication::translate("HikariSub.Project",
                                                            "%1 could not be read, so its settings don’t apply. It is "
                                                            "kept as %2.")
                                    .arg(QString::fromStdString(application::displayPath(problem.file)),
                                         QString::fromStdString(application::displayPath(problem.keptAs))),
                          QString::fromStdString(problem.failure.message), shellWindow);
        for (const auto &id : project->refused())
            m_log->notice(ui::LogController::Warning, title,
                          QCoreApplication::translate("HikariSub.Project",
                                                      "A Project can’t set %1, so the project file’s value is ignored.")
                              .arg(QString::fromStdString(id)),
                          {}, shellWindow);
        for (const auto &id : project->credentials())
            m_log->notice(ui::LogController::Warning, title,
                          projectCredentialNotice(id),
                          {}, shellWindow);
    }
    loadProjectFonts(shellWindow);
    applyProjectTierFiles(shellWindow, root);
    if (m_styleManager)
        m_styleManager->projectChanged();
    if (m_fontCatalogs)
        m_fontCatalogs->projectChanged();
    if (m_shiftTimes)
        m_shiftTimes->setProjectRoot(m_projects->root(m_workspace.activeWindow()));
    if (m_exportRecipes)
        m_exportRecipes->setProjectRoot(m_projects->root(m_workspace.activeWindow()));
    const bool moveTags = v.settings->settings().boolean("translation.autoMoveTagsFromOriginal");
    v.editor->setMoveTags(moveTags);
    v.shell->setRunMarks(moveTags);
    if (shellWindow == m_workspace.activeWindow())
        applyGrammarSettings();
    spellingRefresh();
    if (m_inlineAi)
        m_inlineAi->projectChanged();
    if (m_apiHost)
        m_apiHost->observe();
}

std::map<int, std::optional<plugins::ProjectPlugins>> Application::windowPlugins() const
{
    std::map<int, std::optional<plugins::ProjectPlugins>> windows;
    for (const int window : sessionWindows()) {
        const auto &settings = *views(window).settings;
        const auto *project = settings.trusted() ? settings.project() : nullptr;
        auto &entry = windows[window];
        if (!project || !project->hasTable("plugins"))
            continue;
        const auto table = project->plugins();
        plugins::ProjectPlugins plugins{table.enabled, table.disabled, {}};
        for (const auto &[id, json] : table.settingsJson)
            if (auto parsed = api::Json::parse(json))
                plugins.settings.emplace(id, std::move(*parsed));
        entry = std::move(plugins);
    }
    return windows;
}

QVariantList Application::projectPluginSettings(int shellWindow) const
{
    QVariantList out;
    if (!m_pluginManager)
        return out;
    const auto windows = windowPlugins();
    const auto found = windows.find(shellWindow);
    const plugins::ProjectPlugins *project = found == windows.end() || !found->second ? nullptr : &*found->second;
    for (const QVariant &entry : m_pluginManager->plugins()) {
        QVariantMap plugin = entry.toMap();
        if (!plugin.value(QStringLiteral("enabled")).toBool())
            continue;
        const api::Json *own = nullptr;
        if (project)
            if (const auto found = project->settings.find(plugin.value(QStringLiteral("id")).toString().toStdString());
                found != project->settings.end())
                own = &found->second;
        QVariantList settings;
        for (const QVariant &row : plugin.value(QStringLiteral("settings")).toList()) {
            QVariantMap setting = row.toMap();
            if (!setting.value(QStringLiteral("projectable")).toBool())
                continue;
            if (const api::Json *value = own ? own->find(setting.value(QStringLiteral("id")).toString().toStdString()) : nullptr)
                setting.insert(QStringLiteral("project"), toVariant(*value));
            settings << setting;
        }
        if (settings.isEmpty())
            continue;
        plugin.insert(QStringLiteral("settings"), settings);
        out << plugin;
    }
    return out;
}

namespace {

std::unique_ptr<toml::node> tomlOf(const api::Json &value)
{
    if (value.isBool())
        return std::make_unique<toml::value<bool>>(value.asBool());
    if (value.isInt())
        return std::make_unique<toml::value<std::int64_t>>(value.asInt());
    if (value.isNumber())
        return std::make_unique<toml::value<double>>(value.asNumber());
    if (value.isString())
        return std::make_unique<toml::value<std::string>>(value.asString());
    auto list = std::make_unique<toml::array>();
    for (const api::Json &item : value.asArray())
        list->push_back(item.asString());
    return list;
}

}

QString Application::setProjectPluginSetting(int shellWindow, const QString &plugin, const QString &setting, const QString &json)
{
    const auto value = api::Json::parse(json.toStdString());
    auto &settings = *views(shellWindow).settings;
    ui::ProjectFile *project = settings.trusted() ? settings.project() : nullptr;
    const auto manifest = m_pluginManager ? m_pluginManager->manifest(plugin.toStdString()) : std::nullopt;
    if (!value || !project || !manifest)
        return QCoreApplication::translate("HikariSub.Options", "This window has no trusted project to keep it in.");
    const auto declared = std::ranges::find(manifest->settings, setting.toStdString(), &plugins::Setting::id);
    if (declared == manifest->settings.end() || !plugins::projectable(*declared))
        return QCoreApplication::translate("HikariSub.Options", "A project can’t set “%1”.")
            .arg(declared == manifest->settings.end() ? setting : QString::fromStdString(declared->title));
    if (!value->isNull())
        if (const auto refused = plugins::settingRefusal(*declared, *value))
            return QString::fromStdString(*refused);
    const auto node = value->isNull() ? nullptr : tomlOf(*value);
    if (!project->setPluginSetting(manifest->id, declared->id, node.get()))
        return QCoreApplication::translate("HikariSub.Options", "project.toml can’t be written.");
    projectScriptsAndPluginsChanged();
    if (m_pluginRuntime)
        m_pluginRuntime->resendSetting(*manifest, declared->id);
    return {};
}

void Application::projectScriptsAndPluginsChanged()
{
    if (m_automation)
        m_automation->projectsChanged();
    if (m_pluginRuntime)
        m_pluginRuntime->projectsChanged();
}

void Application::loadProjectFonts(int shellWindow)
{
    const auto *project = views(shellWindow).settings->project();
    std::vector<QString> folders = project ? project->fontFolders() : std::vector<QString>();
    const auto known = m_projectFonts.find(shellWindow);
    if (known == m_projectFonts.end() ? folders.empty() : known->second.folders == folders)
        return;
    ProjectFonts loaded{folders, {}};
    for (const QString &folder : folders) {
        auto fonts = FontCatalogsController::folderFontLeases(folder);
        if (!fonts) {
            m_log->notice(ui::LogController::Warning, QCoreApplication::translate("HikariSub.Project", "Project settings"),
                          QCoreApplication::translate("HikariSub.Project", "The project font folder %1 can’t be opened.")
                              .arg(QDir::toNativeSeparators(folder)));
            continue;
        }
        std::ranges::move(*fonts, std::back_inserter(loaded.fonts));
    }
    if (folders.empty())
        m_projectFonts.erase(shellWindow);
    else
        m_projectFonts[shellWindow] = std::move(loaded);
    subtitleFontsChanged();
}

QString Application::projectFontFolder(int shellWindow) const
{
    const auto found = m_projectFonts.find(shellWindow);
    return found == m_projectFonts.end() || found->second.folders.empty() ? QString()
                                                                           : QDir::toNativeSeparators(found->second.folders.front());
}

bool Application::projectNeedsTrust(int shellWindow) const
{
    return !projectTrustReasons(shellWindow).isEmpty();
}

void Application::trustProject(int shellWindow)
{
    const QString root = views(shellWindow).settings->root();
    if (root.isEmpty())
        return;
    QStringList folders = m_settings->list("trust.folders");
    const QString folder = QDir::toNativeSeparators(root);
    if (!folders.contains(folder))
        m_settings->setValue(QStringLiteral("trust.folders"), folders << folder);
    m_settings->sync();
    emit projectsChanged();
}

QVariantMap Application::projectPlugins(int shellWindow) const
{
    const auto &settings = *views(shellWindow).settings;
    const auto *project = settings.project();
    if (!project)
        return {};
    const auto table = project->plugins();
    QStringList named;
    const auto name = [&](const std::string &id) {
        if (!named.contains(QString::fromStdString(id)))
            named << QString::fromStdString(id);
    };
    std::ranges::for_each(table.enabled, name);
    std::ranges::for_each(table.disabled, name);
    for (const auto &[id, json] : table.settingsJson)
        name(id);
    return {{QStringLiteral("trusted"), settings.trusted()},
            {QStringLiteral("named"), named},
            {QStringLiteral("missing"), m_pluginRuntime ? m_pluginRuntime->missingIn(shellWindow) : QStringList()}};
}

bool Application::windowEmpty(int shellWindow) const
{
    if (!m_projects->root(shellWindow).isEmpty())
        return false;
    if (windowHome(shellWindow))
        return true;
    return m_workspace.activeWindow() == shellWindow && m_workspace.tabs(shellWindow).size() == 1 && targetUntouched();
}

void Application::offerProjectFor(application::DocumentId document, const QString &path)
{
    const int window = m_workspace.window(document).value_or(m_workspace.activeWindow());
    if (!m_projects->root(window).isEmpty())
        return;
    const auto found =
        application::nearestProjectRoot(std::filesystem::path(QFileInfo(path).absoluteFilePath().toStdU16String()));
    const QString root = found ? ProjectWindows::canonicalFolder(QString::fromStdU16String(found->u16string())) : QString();
    if (root.isEmpty() || m_projects->windowOf(root))
        return;
    if (projectTrusted(root))
        m_projects->set(window, root);
    else
        emit projectOffered(window, root, QString::fromStdString(application::projectName(*found)));
}

QVariantMap Application::openFolder(const QString &path, int shellWindow, int request)
{
    const QString root = ProjectWindows::canonicalFolder(path);
    if (root.isEmpty()) {
        m_log->notice(ui::LogController::Error, QCoreApplication::translate("HikariSub.Project", "Open folder"),
                      QCoreApplication::translate("HikariSub.Project", "%1 is not a folder.")
                          .arg(QDir::toNativeSeparators(path)));
        return {{QStringLiteral("ok"), false}};
    }
    const auto open = m_projects->windowOf(root);
    int window = shellWindow;
    switch (application::placeFolder(open.has_value(), windowEmpty(shellWindow),
                                     static_cast<application::WindowRequest>(request))) {
    case application::FolderPlace::Focus:
        window = *open;
        break;
    case application::FolderPlace::Current:
        m_projects->set(shellWindow, root);
        break;
    case application::FolderPlace::NewWindow:
        if (const auto opened = openWindowBeside(shellWindow))
            window = *opened;
        else
            return {{QStringLiteral("ok"), false}};
        m_projects->set(window, root);
        break;
    }
    if (QQuickWindow *shown = shellQuickWindow(window)) {
        shown->raise();
        shown->requestActivate();
    }
    activateShellWindow(window);
    return {{QStringLiteral("ok"), true}, {QStringLiteral("window"), window}};
}

QVariantList Application::reviewCloseProject(int shellWindow)
{
    if (m_projects->root(shellWindow).isEmpty())
        return {};
    activateShellWindow(shellWindow);
    m_projectClosing = shellWindow;
    return reviewClose(QStringLiteral("project"));
}

void Application::closeProject(int shellWindow)
{
    keepProjectTabs(shellWindow);
    for (const auto id : m_workspace.tabs(shellWindow))
        closeDocument(id);
    m_projects->set(shellWindow, {});
}

QVariantMap Application::projectLastTabs(int shellWindow) const
{
    const QString root = m_projects->root(shellWindow);
    const auto session = root.isEmpty() || !m_workspace.tabs(shellWindow).empty() ? std::nullopt : m_projects->lastTabs(root);
    const QStringList names = sessionNames(session);
    return {{QStringLiteral("count"), session ? static_cast<int>(session->tabs.size()) : 0},
            {QStringLiteral("names"), names}};
}

bool Application::reopenProjectTabs(int shellWindow)
{
    const QString root = m_projects->root(shellWindow);
    if (root.isEmpty() || !m_workspace.tabs(shellWindow).empty() || m_pendingSession)
        return false;
    auto session = m_projects->lastTabs(root);
    if (!session)
        return false;
    activateShellWindow(shellWindow);
    PendingSession pending = stageSession(std::move(*session));
    pending.intoWindow = shellWindow;
    m_pendingSession = std::move(pending);
    applySession();
    return true;
}

QString Application::projectMoveText(int shellWindow) const
{
    const QString name = m_projects->name(shellWindow);
    return name.isEmpty() ? QString()
                          : QCoreApplication::translate("HikariSub.Project", "This tab now uses the project %1.").arg(name);
}

QStringList Application::explorerExcludes(int shellWindow) const
{
    QStringList excludes;
    for (const auto &pattern : windowSettings(shellWindow).list("explorer.exclude"))
        excludes << QString::fromStdString(pattern);
    return excludes;
}

int Application::tabOfFile(int shellWindow, const QString &path) const
{
    const QString wanted = QFileInfo(path).canonicalFilePath();
    if (wanted.isEmpty())
        return -1;
    int index = 0;
    for (const auto id : m_workspace.tabs(shellWindow)) {
        if (const auto destination = m_files->destination(id);
            destination && QFileInfo(QString::fromStdString(destination->value)).canonicalFilePath() == wanted)
            return index;
        ++index;
    }
    return -1;
}

}
