#pragma once

#include "hikari/api/json.h"
#include "hikari/minisign/minisign.h"
#include "hikari/plugins/manifest.h"
#include "hikari/plugins/registry.h"

#include <cstdint>
#include <expected>
#include <filesystem>
#include <map>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::plugins {

// The key that signs the marketplace's index.json, separate from the release key (ADR 0022).
inline constexpr std::string_view kMarketplaceKey = "RWRj5HLU1C1i70gsNZclt1QV9nnY1f2sCHn+OGCw3Jok59Ox8sXliEoH";
// HikariSub's own author key, which alone may sign plugins under the hikarisub handle (ADR 0028).
inline constexpr std::string_view kOfficialKey = "RWQwy4ukzuuZw1Rmfuf/pEwiEwWJhmXWHE8xGwRY6bWV/DRGBz3PbmYK";

// Who the "By HikariSub" badge is for: ids under `handle` signed with `key`.
struct OfficialAuthor {
    std::string handle;
    minisign::PublicKey key;

    static OfficialAuthor hikarisub();
    bool owns(std::string_view id, const std::optional<minisign::PublicKey> &signer) const;
};

// docs/schemas/marketplace-index.schema.json, compiled in.
std::string_view marketplaceIndexSchema();

struct Revocation {
    std::string reason;
    std::string date;
};

struct ListedScreenshot {
    std::string url;
    std::string caption;
};

struct ListedVersion {
    std::string version;
    std::int64_t api = 1;
    bool unrestricted = false;
    std::string name;
    std::string summary;
    std::string description;
    std::string license;
    std::string homepage;
    std::vector<std::string> authors;
    api::Json permissions = api::Json::object();
    std::string url;
    std::string sha256;
    std::int64_t size = 0;
    // False when the version has per-platform packages and none for this computer; url, sha256 and size are then empty.
    bool forThisComputer = true;
    std::string published;
    std::string changelog;
    std::string icon;
    std::vector<ListedScreenshot> screenshots;
    std::string readme;
    std::optional<Revocation> revoked;
};

struct Listing {
    std::string id;
    std::string author;
    std::string authorName;
    std::string repo;
    minisign::PublicKey publicKey;
    std::vector<std::string> categories;
    std::optional<Revocation> revoked;
    std::vector<ListedVersion> versions; // newest first

    // The newest version this HikariSub can run that isn't revoked; null when none is.
    const ListedVersion *newest(std::int64_t apiVersion) const;
};

struct MarketIndex {
    std::int64_t serial = 0;
    std::string generated;
    std::map<std::int64_t, std::string> apiVersions; // the first HikariSub version with each API number
    std::vector<std::string> featured;
    std::vector<Listing> plugins;

    const Listing *find(std::string_view id) const;
};

struct IndexRefusal {
    enum class Kind { Signature, OtherFile, Older, Malformed };
    Kind kind = Kind::Malformed;
    std::string detail;
};

// Checks the signature against `trusted`, then that its trusted comment names this index.json
// and its serial, and that the serial isn't below `highestSeen`; only then reads the JSON.
std::expected<MarketIndex, IndexRefusal> readIndex(std::span<const std::byte> bytes, std::string_view signature,
                                                   std::span<const minisign::PublicKey> trusted, std::int64_t highestSeen);

inline constexpr std::size_t kMaxIndexTextsBytes = 8 * 1024 * 1024;

// index-i18n.json: the marketplace's text in other languages, for the index.json of the same serial.
struct MarketTexts {
    // By plugin id, version and language, the text at a JSON pointer into the version's entry in index.json.
    api::Json plugins = api::Json::object();
};

// The texts when `bytes` is at most kMaxIndexTextsBytes, the signature verifies with `trusted`, and its trusted comment
// names index-i18n.json and `serial`; nothing otherwise, and the marketplace shows English.
std::optional<MarketTexts> readIndexTexts(std::span<const std::byte> bytes, std::string_view signature,
                                          std::span<const minisign::PublicKey> trusted, std::int64_t serial);

// `listed` in `locale` ("" for English), looked up as hikari.i18n.t does. Only the name, summary, description, screenshot
// captions, permission reasons and files titles change, and only where the listing already has that text.
ListedVersion inLanguage(ListedVersion listed, std::string_view id, const MarketTexts &texts, std::string_view locale);

// Why downloaded bytes aren't the package the index lists, or nothing.
std::optional<std::string> listedPackageProblem(const ListedVersion &listed, std::span<const std::byte> bytes);
// Why the package's manifest doesn't match its listing: another id, version, tier or API, or
// another author key than the listing's or the one pinned at first install.
std::optional<std::string> listedManifestProblem(const Listing &listing, const ListedVersion &listed, const Manifest &manifest,
                                                 const std::optional<minisign::PublicKey> &pinned);

// Why the installed `version` of `listing` must be turned off, with the version to offer instead
// (the newest one this HikariSub can run that isn't revoked; "" when there's none, or when the whole
// plugin is revoked); nullopt when it may run.
std::optional<Revoked> revocation(const Listing &listing, std::string_view version, std::int64_t apiVersion);

// The highest index serial HikariSub has accepted, kept in <user folder>/marketplace.json; 0 when none.
std::int64_t loadHighestSerial(const std::filesystem::path &file);
bool saveHighestSerial(const std::filesystem::path &file, std::int64_t serial);

// The plugin id of exactly `hikarisub://plugin/install?id=<id>`, an id fitting the manifest's pattern; the
// only link the marketplace website sends. nullopt for anything else, including any extra or encoded part.
std::optional<std::string> installLinkId(std::string_view link);

}
