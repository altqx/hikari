#include "whats_new_content.h"

#include "hikari/application/update_check.h"

#include <QCoreApplication>
#include <QDir>
#include <QEvent>
#include <QFile>
#include <QFileInfo>
#include <QVariantMap>

#include <toml++/toml.hpp>

#include <algorithm>
#include <optional>
#include <string>

namespace hikari::ui {

namespace {

constexpr const char *kContext = "HikariSub.WhatsNew";

// lupdate reads these; a whats-new file's caption, names and texts must each be one of them.
constexpr const char *kTexts[] = {
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "HikariSub’s new look"),
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "A quieter look"),
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "Calmer colours, document tabs in the title bar, and a Home page that puts your work first."),
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "Full screen, for typesetting too"),
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "A Simple mode keeps the whole picture in view with its controls below, and you can edit and step through styles without leaving."),
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "Settings in one window"),
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "Search finds any setting, and every change applies at once."),
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "More from plugins"),
    QT_TRANSLATE_NOOP("HikariSub.WhatsNew", "Plugins can add formats, themes, icons, layouts, style catalogues and dictionaries, and can be written in any language."),
};

QString translated(const std::optional<std::string> &text)
{
    return text ? QCoreApplication::translate(kContext, text->c_str()) : QString();
}

std::optional<application::SemVer> versionOf(const QFileInfo &file)
{
    return application::parseSemVer(file.completeBaseName().toStdString());
}

std::optional<toml::table> parsed(const QString &path)
{
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly))
        return std::nullopt;
    try {
        return toml::parse(file.readAll().toStdString());
    } catch (const toml::parse_error &) {
        return std::nullopt;
    }
}

QUrl pictureUrl(const QString &folder, const QString &name)
{
    if (name.isEmpty())
        return {};
    const QString path = QDir(folder).filePath(name);
    return path.startsWith(QLatin1Char(':')) ? QUrl(QStringLiteral("qrc") + path) : QUrl::fromLocalFile(path);
}

}

WhatsNewContent::WhatsNewContent(QObject *parent) : QObject(parent)
{
    if (QCoreApplication *app = QCoreApplication::instance())
        app->installEventFilter(this);
}

bool WhatsNewContent::eventFilter(QObject *watched, QEvent *event)
{
    if (watched == QCoreApplication::instance() && event->type() == QEvent::LanguageChange)
        read();
    return QObject::eventFilter(watched, event);
}

void WhatsNewContent::setVersion(const QString &version)
{
    if (version == m_version)
        return;
    m_version = version;
    read();
}

void WhatsNewContent::setFolder(const QString &folder)
{
    if (folder == m_folder)
        return;
    m_folder = folder;
    read();
}

QString WhatsNewContent::fileFor(const QString &folder, const QString &version)
{
    const auto running = application::parseSemVer(version.toStdString());
    if (!running)
        return {};
    QString best;
    std::optional<application::SemVer> bestVersion;
    for (const QFileInfo &file : QDir(folder).entryInfoList({QStringLiteral("*.toml")}, QDir::Files)) {
        const auto candidate = versionOf(file);
        if (!candidate || application::compareSemVer(*candidate, *running) > 0)
            continue;
        if (!bestVersion || application::compareSemVer(*candidate, *bestVersion) > 0) {
            bestVersion = candidate;
            best = file.filePath();
        }
    }
    return best;
}

void WhatsNewContent::read()
{
    m_caption.clear();
    m_picture.clear();
    m_credit.clear();
    m_items.clear();
    const QString path = fileFor(m_folder, m_version);
    if (const auto table = path.isEmpty() ? std::nullopt : parsed(path)) {
        m_caption = translated((*table)["caption"].value<std::string>());
        m_picture = pictureUrl(m_folder, QString::fromStdString((*table)["picture"].value_or(std::string())));
        m_credit = QString::fromStdString((*table)["credit"].value_or(std::string()));
        if (const auto *items = (*table)["item"].as_array()) {
            for (const toml::node &node : *items) {
                const auto *item = node.as_table();
                if (!item || m_items.size() == kMaxItems)
                    continue;
                m_items.append(QVariantMap{
                    {QStringLiteral("icon"), QString::fromStdString((*item)["icon"].value_or(std::string()))},
                    {QStringLiteral("name"), translated((*item)["name"].value<std::string>())},
                    {QStringLiteral("text"), translated((*item)["text"].value<std::string>())},
                });
            }
        }
    }
    emit changed();
}

QStringList WhatsNewContent::sourceTexts(const QString &folder)
{
    QStringList texts;
    const auto add = [&texts](const toml::node_view<const toml::node> &node) {
        if (const auto text = node.value<std::string>())
            texts << QString::fromStdString(*text);
    };
    for (const QFileInfo &file : QDir(folder).entryInfoList({QStringLiteral("*.toml")}, QDir::Files)) {
        const auto table = parsed(file.filePath());
        if (!table) {
            texts << file.fileName();
            continue;
        }
        const toml::table &content = *table;
        add(content["caption"]);
        if (const auto *items = content["item"].as_array()) {
            for (const toml::node &node : *items) {
                if (const auto *item = node.as_table()) {
                    add((*item)["name"]);
                    add((*item)["text"]);
                }
            }
        }
    }
    return texts;
}

QStringList WhatsNewContent::untranslatedTexts(const QString &folder)
{
    QStringList missing;
    for (const QString &text : sourceTexts(folder)) {
        if (std::none_of(std::begin(kTexts), std::end(kTexts),
                         [&text](const char *known) { return text == QString::fromUtf8(known); }))
            missing << text;
    }
    return missing;
}

}
