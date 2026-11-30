#include "hikari/plugins/text.h"

#include <algorithm>

namespace hikari::plugins {

using api::Json;

std::vector<std::string> catalogFiles(std::string_view locale)
{
    std::vector<std::string> names{"en"};
    if (const auto cut = locale.find('_'); cut != std::string_view::npos && cut > 0)
        names.emplace_back(locale.substr(0, cut));
    if (!locale.empty() && locale != "en")
        names.emplace_back(locale);
    std::vector<std::string> files;
    for (const std::string &name : names)
        if (std::ranges::find(files, "i18n/" + name + ".json") == files.end())
            files.push_back("i18n/" + name + ".json");
    return files;
}

std::expected<void, std::string> mergeCatalog(Json &catalog, std::string_view text, std::string_view shown)
{
    auto parsed = Json::parse(text);
    if (!parsed || !parsed->isObject() ||
        !std::ranges::all_of(parsed->asObject(), [](const Json::Member &m) { return m.value.isString(); }))
        return std::unexpected(std::string(shown) + " must be a JSON object of strings");
    for (auto &member : parsed->asObject())
        catalog[member.key] = std::move(member.value);
    return {};
}

std::optional<std::string_view> textKey(std::string_view text)
{
    if (text.size() < 3 || text.front() != '%' || text.back() != '%')
        return std::nullopt;
    const std::string_view key = text.substr(1, text.size() - 2);
    const auto allowed = [](char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-';
    };
    if (!std::ranges::all_of(key, allowed))
        return std::nullopt;
    return key;
}

std::string localized(std::string_view text, const Json &catalog)
{
    if (const auto key = textKey(text))
        if (const Json *found = catalog.find(*key); found && found->isString())
            return found->asString();
    return std::string(text);
}

}
