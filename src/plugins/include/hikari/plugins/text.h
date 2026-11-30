#pragma once

#include "hikari/api/json.h"

#include <cstddef>
#include <expected>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::plugins {

inline constexpr std::size_t kMaxCatalogBytes = 1u << 20;

// The i18n/ files a plugin's text comes from for HikariSub's `locale` ("" for English), in the order they apply:
// en.json, then <language>.json, then <locale>.json, each overriding the one before.
std::vector<std::string> catalogFiles(std::string_view locale);

// Adds one i18n file's strings to `catalog`; `shown` names the file in the reason it isn't a JSON object of strings.
std::expected<void, std::string> mergeCatalog(api::Json &catalog, std::string_view text, std::string_view shown);

// The key of a manifest text written as %key%, or nothing for plain text.
std::optional<std::string_view> textKey(std::string_view text);

// The catalog's text for a %key%; plain text, or a key the catalog lacks, comes back as written.
std::string localized(std::string_view text, const api::Json &catalog);

}
