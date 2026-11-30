#pragma once

#include "hikari/plugins/manifest.h"

#include <filesystem>
#include <functional>
#include <optional>
#include <string>
#include <string_view>

namespace hikari::plugins {

struct PackageFile;

// Visits every text of the manifest the user can see, with its JSON pointer, settings' definitions included;
// a returned string replaces the text.
using TextVisit = std::function<std::optional<std::string>(std::string_view text, const std::string &at)>;
void rewriteText(Manifest &manifest, const TextVisit &visit);

// Puts the catalog's text in place of each %key%. AI tool descriptions and `englishName` take `english`'s, since
// the AI reads them in English.
void localize(Manifest &manifest, const api::Json &catalog, const api::Json &english);

// localize() with the catalogs of the plugin folder at `folder`; a broken i18n/ file leaves the manifest as written.
void localizeIn(Manifest &manifest, const std::filesystem::path &folder, std::string_view locale);

// Copies each text of `from` into `into` in walk order, for a manifest that differs only in its texts.
void copyText(Manifest &into, const Manifest &from);

// The first %key% that `english` (the package's i18n/en.json) lacks: its pointer and its key.
std::optional<std::pair<std::string, std::string>> missingText(const Manifest &manifest, const api::Json &english);

// The plugin's catalog for `locale`, merged from its i18n/ files as plugins::catalogFiles orders them.
std::expected<api::Json, std::string> catalogIn(const std::filesystem::path &folder, std::string_view locale);
std::expected<api::Json, std::string> catalogIn(const std::vector<PackageFile> &files, std::string_view locale);

}
