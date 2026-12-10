#include "hikari/app/plugin_themes.h"

#include "hikari/api/json.h"
#include "hikari/plugins/text.h"

#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QSet>

#include <cstdint>
#include <map>
#include <set>

namespace hikari::app {

QString pluginThemeId(const std::string &plugin, const std::string &theme)
{
    return QStringLiteral("plugin:%1/%2").arg(QString::fromStdString(plugin), QString::fromStdString(theme));
}

std::vector<PluginTheme> pluginThemesOf(const std::string &id, const plugins::Manifest &manifest,
                                        const std::filesystem::path &root, bool shown, const api::Json &texts)
{
    std::vector<PluginTheme> out;
    for (const plugins::ColourTheme &theme : manifest.themes)
        out.push_back({pluginThemeId(id, theme.id), QString::fromStdString(theme.title), QString::fromStdString(manifest.name),
                       themes::typeFromName(theme.type).value_or(themes::Type::Dark),
                       (root / std::filesystem::path(std::u8string(theme.path.begin(), theme.path.end()))).make_preferred(),
                       shown, texts});
    return out;
}

namespace {

QByteArray readFile(const std::filesystem::path &path)
{
    QFile file(QString::fromStdU16String(path.u16string()));
    return file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
}

std::filesystem::path under(const std::filesystem::path &root, const std::string &path)
{
    return (root / std::filesystem::path(std::u8string(path.begin(), path.end()))).make_preferred();
}

}

void addPluginIcons(PluginIcons &into, const std::string &id, const plugins::Manifest &manifest,
                    const std::filesystem::path &root)
{
    static const QSet<QString> knownRoles = [] {
        const QStringList all = ui::icons::roles();
        return QSet<QString>(all.cbegin(), all.cend());
    }();
    for (const plugins::IconTheme &theme : manifest.iconThemes) {
        ui::icons::PluginIconTheme loaded{pluginThemeId(id, theme.id), QString::fromStdString(theme.title),
                                          QString::fromStdString(manifest.name), {}};
        const std::filesystem::path folder = under(root, theme.folder);
        const QDir dir(QString::fromStdU16String(folder.u16string()));
        for (const QString &fileName : dir.entryList({QStringLiteral("*.svg")}, QDir::Files)) {
            const QString role = fileName.chopped(4);
            if (!knownRoles.contains(role))
                continue;
            if (QByteArray svg = readFile(folder / fileName.toStdU16String()); !svg.isEmpty())
                loaded.icons.insert(role, std::move(svg));
        }
        into.themes.push_back(std::move(loaded));
    }
    for (const plugins::OwnIcon &icon : manifest.icons)
        if (QByteArray svg = readFile(under(root, icon.path)); !svg.isEmpty())
            into.own.insert(ui::icons::pluginIconRole(QString::fromStdString(id), QStringLiteral("own:") + QString::fromStdString(icon.id)),
                            std::move(svg));
}

void syncPluginIcons(PluginIcons icons)
{
    std::vector<QString> going;
    for (const ui::icons::PluginIconTheme &installed : ui::icons::themes())
        if (std::ranges::find(icons.themes, installed.id, &ui::icons::PluginIconTheme::id) == icons.themes.end())
            going.push_back(installed.id);
    for (const QString &id : going)
        ui::icons::uninstallTheme(id);
    for (ui::icons::PluginIconTheme &theme : icons.themes)
        ui::icons::installTheme(std::move(theme));
    ui::icons::setOwnIcons(std::move(icons.own));
}

namespace {

struct CachedThemeFile {
    std::filesystem::file_time_type mtime{};
    std::uintmax_t size = 0;
    std::expected<themes::ThemeFile, themes::Problem> parsed;
};

}

QStringList syncPluginThemes(const std::vector<PluginTheme> &themes)
{
    static std::map<std::filesystem::path, CachedThemeFile> cache;
    std::set<std::filesystem::path> seenPaths;
    QStringList problems;
    std::vector<ui::theme::Entry> entries;
    entries.reserve(themes.size());
    for (const PluginTheme &theme : themes) {
        if (!theme.shown) {
            if (!ui::theme::find(theme.id))
                ui::theme::fallBackFrom(theme.id, theme.type);
            continue;
        }
        seenPaths.insert(theme.file);
        std::error_code ec;
        const auto size = std::filesystem::file_size(theme.file, ec);
        const auto mtime = ec ? std::filesystem::file_time_type{} : std::filesystem::last_write_time(theme.file, ec);
        std::expected<themes::ThemeFile, themes::Problem> loaded = std::unexpected(themes::Problem{});
        const auto cached = !ec ? cache.find(theme.file) : cache.end();
        if (cached != cache.end() && cached->second.size == size && cached->second.mtime == mtime) {
            loaded = cached->second.parsed;
        } else {
            QFile file(QString::fromStdU16String(theme.file.u16string()));
            const QByteArray json = file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
            loaded = themes::load(std::string_view(json.constData(), std::size_t(json.size())));
            if (!ec)
                cache.insert_or_assign(theme.file, CachedThemeFile{mtime, size, loaded});
            else
                cache.erase(theme.file);
        }
        if (!loaded) {
            problems << QStringLiteral("%1: %2 %3").arg(theme.title, QString::fromStdString(loaded.error().path),
                                                       QString::fromStdString(loaded.error().message));
            continue;
        }
        for (themes::AccentChoice &accent : loaded->accents)
            accent.title = plugins::localized(accent.title, theme.texts);
        entries.push_back({theme.id, theme.title, theme.plugin, std::move(*loaded)});
    }
    std::erase_if(cache, [&](const auto &entry) { return !seenPaths.contains(entry.first); });
    ui::theme::setPluginThemes(std::move(entries));
    return problems;
}

namespace {

std::string slugOf(const QString &themeId)
{
    std::string slug;
    for (const QChar c : themeId.mid(themeId.lastIndexOf(QLatin1Char('/')) + 1)) {
        if (c.isUpper() && !slug.empty() && slug.back() != '-')
            slug += '-';
        const char ascii = c.toLower().toLatin1();
        if ((ascii >= 'a' && ascii <= 'z') || (ascii >= '0' && ascii <= '9'))
            slug += ascii;
        else if (!slug.empty() && slug.back() != '-')
            slug += '-';
    }
    while (!slug.empty() && slug.back() == '-')
        slug.pop_back();
    return slug.empty() ? std::string("theme") : slug;
}

QString author()
{
    for (const char *name : {"USER", "USERNAME"})
        if (const QString user = qEnvironmentVariable(name); !user.isEmpty())
            return user;
    return QDir::home().dirName();
}

bool writeFile(const std::filesystem::path &path, const std::string &text)
{
    QFile file(QString::fromStdU16String(path.u16string()));
    return file.open(QIODevice::WriteOnly | QIODevice::NewOnly)
        && file.write(text.data(), qint64(text.size())) == qint64(text.size()) && file.flush();
}

}

std::expected<std::filesystem::path, QString> writeThemePlugin(const ui::theme::Entry &theme,
                                                               const std::filesystem::path &parent,
                                                               const std::function<bool(const std::string &id)> &taken)
{
    const std::string slug = slugOf(theme.id);
    const std::string title = QCoreApplication::translate("HikariSub.Plugins", "%1 copy", "a theme plugin saved from a theme")
                                  .arg(ui::theme::shownTitle(theme))
                                  .toStdString();
    std::string id, name;
    std::filesystem::path folder;
    for (int n = 1;; ++n) {
        name = slug + "-copy" + (n > 1 ? "-" + std::to_string(n) : std::string());
        id = "local." + name;
        folder = parent / name;
        std::error_code ignored;
        if (!taken(id) && !std::filesystem::exists(folder, ignored))
            break;
    }

    const std::string themeFile = "themes/" + slug + ".json";
    api::Json manifest = api::Json::object(
        {{"id", id},
         {"name", title},
         {"version", "1.0.0"},
         {"api", 1},
         {"authors", api::Json::array({author().toStdString()})},
         {"contributes",
          api::Json::object({{"themes", api::Json::array({api::Json::object({{"id", slug},
                                                                             {"title", title},
                                                                             {"type", themes::typeName(theme.file.type)},
                                                                             {"path", themeFile}})})}})}});
    const auto failed = [&folder] {
        return std::unexpected(QCoreApplication::translate("HikariSub.Plugins", "Can’t write the theme plugin to %1.")
                                   .arg(QDir::toNativeSeparators(QString::fromStdU16String(folder.u16string()))));
    };
    std::error_code error;
    if (!std::filesystem::create_directories(folder / "themes", error))
        return failed();
    if (!writeFile(folder / "hikari-plugin.json", manifest.dump(2) + "\n")
        || !writeFile(folder / std::filesystem::path(themeFile).make_preferred(), themes::write(themes::complete(theme.file))))
        return failed();
    return folder;
}

}
