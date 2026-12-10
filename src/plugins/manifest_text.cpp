#include "hikari/plugins/manifest_text.h"

#include "hikari/plugins/package.h"
#include "hikari/plugins/text.h"

#include <algorithm>
#include <fstream>

namespace hikari::plugins {

using api::Json;

namespace {

class Walk {
public:
    explicit Walk(const TextVisit &visit) : m_visit(visit) {}

    void text(std::string &value, const std::string &at)
    {
        if (auto replaced = m_visit(value, at))
            value = std::move(*replaced);
    }

    void text(std::optional<std::string> &value, const std::string &at)
    {
        if (value)
            text(*value, at);
    }

    void json(Json &value, const std::string &at)
    {
        if (!value.isString())
            return;
        if (auto replaced = m_visit(value.asString(), at))
            value = Json(std::move(*replaced));
    }

    template <typename T, typename Each> void list(std::vector<T> &items, const std::string &at, Each each)
    {
        for (std::size_t i = 0; i < items.size(); ++i)
            each(items[i], at + "/" + std::to_string(i));
    }

    void setting(Setting &setting, const std::string &at)
    {
        text(setting.title, at + "/title");
        if (!setting.definition.isObject())
            return;
        for (const char *key : {"title", "description", "group", "deprecated", "placeholder"})
            if (setting.definition.find(key))
                json(setting.definition[key], at + "/" + key);
        if (setting.definition.find("keywords") && setting.definition["keywords"].isArray()) {
            Json::Array &keywords = setting.definition["keywords"].asArray();
            for (std::size_t i = 0; i < keywords.size(); ++i)
                json(keywords[i], at + "/keywords/" + std::to_string(i));
        }
        if (setting.definition.find("options") && setting.definition["options"].isArray()) {
            Json::Array &options = setting.definition["options"].asArray();
            for (std::size_t i = 0; i < options.size(); ++i)
                if (options[i].isObject() && options[i].find("title"))
                    json(options[i]["title"], at + "/options/" + std::to_string(i) + "/title");
        }
    }

private:
    const TextVisit &m_visit;
};

std::optional<std::string> readAtMost(const std::filesystem::path &path, std::size_t atMost)
{
    std::ifstream in(path, std::ios::binary | std::ios::ate);
    if (!in)
        return std::nullopt;
    const std::streamoff end = in.tellg();
    in.seekg(0, std::ios::beg);
    if (end >= 0) {
        const std::size_t want = std::min<std::size_t>(static_cast<std::size_t>(end), atMost);
        std::string text(want, '\0');
        if (want > 0) {
            in.read(text.data(), static_cast<std::streamsize>(want));
            text.resize(static_cast<std::size_t>(in.gcount()));
        }
        return text;
    }
    std::string text;
    constexpr std::size_t kChunk = 64 * 1024;
    char buffer[kChunk];
    while (text.size() < atMost && in) {
        const std::size_t take = std::min(kChunk, atMost - text.size());
        in.read(buffer, static_cast<std::streamsize>(take));
        const std::size_t got = static_cast<std::size_t>(in.gcount());
        if (got == 0)
            break;
        text.append(buffer, got);
    }
    return text;
}

std::expected<void, std::string> mergeFrom(Json &catalog, const std::function<std::optional<std::string>(const std::string &)> &read,
                                           std::string_view locale)
{
    for (const std::string &shown : catalogFiles(locale)) {
        const auto text = read(shown);
        if (!text)
            continue;
        if (auto merged = mergeCatalog(catalog, *text, shown); !merged)
            return merged;
    }
    return {};
}

}

void rewriteText(Manifest &m, const TextVisit &visit)
{
    Walk walk(visit);
    walk.text(m.name, "/name");
    walk.text(m.description, "/description");
    walk.text(m.summary, "/summary");
    walk.list(m.screenshots, "/screenshots", [&](Screenshot &s, const std::string &at) { walk.text(s.caption, at + "/caption"); });
    Permissions &p = m.permissions;
    walk.text(p.allDocuments, "/permissions/documents.all");
    walk.text(p.networkReason, "/permissions/network/reason");
    walk.list(p.files, "/permissions/files", [&](FileGrantRequest &f, const std::string &at) {
        walk.text(f.title, at + "/title");
        walk.text(f.reason, at + "/reason");
    });
    walk.text(p.vcsRead, "/permissions/vcs.read");
    walk.text(p.background, "/permissions/background");
    walk.text(p.programs, "/permissions/programs");
    walk.text(p.presence, "/permissions/presence");
    const std::string c = "/contributes/";
    walk.list(m.commands, c + "commands", [&](Command &x, const std::string &at) {
        walk.text(x.title, at + "/title");
        walk.text(x.description, at + "/description");
    });
    walk.list(m.panels, c + "panels", [&](Panel &x, const std::string &at) { walk.text(x.title, at + "/title"); });
    walk.list(m.statusItems, c + "statusItems", [&](StatusItem &x, const std::string &at) {
        walk.text(x.title, at + "/title");
        walk.text(x.text, at + "/text");
        walk.text(x.tooltip, at + "/tooltip");
    });
    walk.list(m.settings, c + "settings", [&](Setting &x, const std::string &at) { walk.setting(x, at); });
    walk.list(m.nodes, c + "nodes", [&](NodeContribution &x, const std::string &at) {
        walk.text(x.title, at + "/title");
        walk.text(x.summary, at + "/summary");
    });
    walk.list(m.formats, c + "formats", [&](FormatContribution &x, const std::string &at) { walk.text(x.title, at + "/title"); });
    walk.list(m.programs, c + "programs", [&](Program &x, const std::string &at) { walk.text(x.title, at + "/title"); });
    const auto titled = [&](ContentFile &x, const std::string &at) { walk.text(x.title, at + "/title"); };
    walk.list(m.styles, c + "styles", titled);
    walk.list(m.graphs, c + "graphs", titled);
    walk.list(m.layouts, c + "layouts", titled);
    walk.list(m.dictionaries, c + "dictionaries", [&](Dictionary &x, const std::string &at) { walk.text(x.title, at + "/title"); });
    walk.list(m.mcpServers, c + "mcpServers", [&](McpServer &x, const std::string &at) {
        walk.text(x.title, at + "/title");
        walk.text(x.description, at + "/description");
    });
    walk.list(m.aiTools, c + "aiTools", [&](AiTool &x, const std::string &at) { walk.text(x.description, at + "/description"); });
    walk.list(m.languageServers, c + "languageServers", [&](LanguageServer &x, const std::string &at) { walk.text(x.title, at + "/title"); });
    walk.list(m.themes, c + "themes", [&](ColourTheme &x, const std::string &at) { walk.text(x.title, at + "/title"); });
    walk.list(m.iconThemes, c + "iconThemes", [&](IconTheme &x, const std::string &at) { walk.text(x.title, at + "/title"); });
}

void localize(Manifest &manifest, const Json &catalog, const Json &english)
{
    manifest.englishName = localized(manifest.name, english);
    rewriteText(manifest, [&](std::string_view text, const std::string &at) -> std::optional<std::string> {
        if (!textKey(text))
            return std::nullopt;
        return localized(text, at.starts_with("/contributes/aiTools/") ? english : catalog);
    });
}

void localizeIn(Manifest &manifest, const std::filesystem::path &folder, std::string_view locale)
{
    const auto english = catalogIn(folder, "");
    if (!english)
        return;
    if (locale.empty() || locale == "en") {
        localize(manifest, *english, *english);
        return;
    }
    Json catalog = *english;
    for (const std::string &shown : catalogFiles(locale)) {
        if (shown == "i18n/en.json")
            continue;
        const auto text = readAtMost(folder / std::filesystem::path(std::u8string(shown.begin(), shown.end())), kMaxCatalogBytes + 1);
        if (!text)
            continue;
        if (!mergeCatalog(catalog, *text, shown))
            return;
    }
    localize(manifest, catalog, *english);
}

void copyText(Manifest &into, const Manifest &from)
{
    std::vector<std::string> texts;
    Manifest source = from;
    rewriteText(source, [&](std::string_view text, const std::string &) -> std::optional<std::string> {
        texts.emplace_back(text);
        return std::nullopt;
    });
    std::size_t next = 0;
    rewriteText(into, [&](std::string_view, const std::string &) -> std::optional<std::string> {
        if (next >= texts.size())
            return std::nullopt;
        return std::move(texts[next++]);
    });
    into.englishName = from.englishName;
}

std::optional<std::pair<std::string, std::string>> missingText(const Manifest &manifest, const Json &english)
{
    std::optional<std::pair<std::string, std::string>> missing;
    Manifest copy = manifest;
    rewriteText(copy, [&](std::string_view text, const std::string &at) -> std::optional<std::string> {
        if (const auto key = textKey(text); key && !missing && !english.find(*key))
            missing.emplace(at, std::string(*key));
        return std::nullopt;
    });
    return missing;
}

std::expected<Json, std::string> catalogIn(const std::filesystem::path &folder, std::string_view locale)
{
    Json catalog = Json::object();
    const auto read = [&](const std::string &shown) -> std::optional<std::string> {
        return readAtMost(folder / std::filesystem::path(std::u8string(shown.begin(), shown.end())), kMaxCatalogBytes + 1);
    };
    if (auto merged = mergeFrom(catalog, read, locale); !merged)
        return std::unexpected(merged.error());
    return catalog;
}

std::expected<Json, std::string> catalogIn(const std::vector<PackageFile> &files, std::string_view locale)
{
    Json catalog = Json::object();
    const auto read = [&](const std::string &shown) -> std::optional<std::string> {
        for (const PackageFile &file : files)
            if (file.path == shown)
                return std::string(reinterpret_cast<const char *>(file.data.data()), file.data.size());
        return std::nullopt;
    };
    if (auto merged = mergeFrom(catalog, read, locale); !merged)
        return std::unexpected(merged.error());
    return catalog;
}

}
