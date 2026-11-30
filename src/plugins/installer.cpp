#include "hikari/plugins/installer.h"

#include "hikari/plugins/manifest_text.h"

#include <algorithm>
#include <fstream>
#include <sstream>
#include <system_error>

namespace hikari::plugins {

namespace fs = std::filesystem;

namespace {

std::string utf8(const fs::path &path)
{
    const std::u8string text = path.u8string();
    return {text.begin(), text.end()};
}

fs::path fromUtf8(std::string_view text)
{
    return fs::path(std::u8string(text.begin(), text.end()));
}

std::unexpected<std::string> failed(std::string_view what, const fs::path &path, const std::error_code &error = {})
{
    std::string message = std::string(what) + " " + utf8(path);
    if (error)
        message += ": " + error.message();
    return std::unexpected(std::move(message));
}

bool needsRetrust(const std::optional<minisign::PublicKey> &signer, const std::optional<minisign::PublicKey> &pinned)
{
    return pinned && signer != pinned;
}

Change changeFrom(const std::optional<InstalledPlugin> &installed, const std::string &version)
{
    if (!installed)
        return Change::Install;
    const int order = compareVersions(version, installed->version);
    return order > 0 ? Change::Update : order == 0 ? Change::Reinstall : Change::Downgrade;
}

std::expected<void, std::string> writeFiles(const fs::path &root, const std::vector<PackageFile> &files)
{
    std::error_code error;
    for (const PackageFile &file : files) {
        const fs::path target = root / fromUtf8(file.path);
        fs::create_directories(target.parent_path(), error);
        if (error)
            return failed("cannot create", target.parent_path(), error);
        std::ofstream out(target, std::ios::binary | std::ios::trunc);
        out.write(reinterpret_cast<const char *>(file.data.data()), std::streamsize(file.data.size()));
        if (!out.flush())
            return failed("cannot write", target);
    }
    return {};
}

// Moves `incoming` to `target`. The copy it replaces goes to `keep` when given, else is deleted.
std::expected<void, std::string> swapIn(const fs::path &incoming, const fs::path &target, const fs::path &old,
                                        const std::optional<fs::path> &keep)
{
    std::error_code error;
    fs::remove_all(old, error);
    const bool replacing = fs::exists(target, error);
    if (replacing) {
        fs::rename(target, old, error);
        if (error)
            return failed("cannot move aside", target, error);
    }
    fs::rename(incoming, target, error);
    if (error) {
        std::error_code ignored;
        if (replacing)
            fs::rename(old, target, ignored);
        return failed("cannot move into place", target, error);
    }
    if (replacing && keep) {
        fs::create_directories(keep->parent_path(), error);
        fs::remove_all(*keep, error);
        fs::rename(old, *keep, error);
    }
    fs::remove_all(old, error);
    return {};
}

std::string keyIn(const Registry &registry, std::string_view id)
{
    std::string dev = devKey(id);
    return registry.contains(dev) ? dev : std::string(id);
}

std::string manifestText(const Package &package)
{
    const auto file = std::ranges::find(package.files, std::string(kManifestName), &PackageFile::path);
    return file == package.files.end() ? std::string()
                                       : std::string(reinterpret_cast<const char *>(file->data.data()), file->data.size());
}

void keepChoices(InstalledPlugin &entry, const InstalledPlugin &old, const Manifest &manifest)
{
    for (const Setting &setting : manifest.settings)
        if (const api::Json *value = setting.secret() ? nullptr : old.settings.find(setting.id);
            value && !settingRefusal(setting, *value))
            entry.settings[setting.id] = *value;
    for (const FileGrantRequest &request : manifest.permissions.files)
        if (const auto grant = old.grants.find(request.id); grant != old.grants.end())
            entry.grants[request.id] = {grant->second.path, grant->second.writable && request.writable};
}

}

Installer::Installer(PluginFolders folders, std::int64_t apiVersion)
    : m_folders(std::move(folders)), m_apiVersion(apiVersion)
{
}

std::expected<Registry, std::string> Installer::registry() const
{
    auto stored = loadRegistry(m_folders.registry);
    if (!stored)
        return stored;
    Registry running;
    for (auto &[key, plugin] : *stored)
        if (plugin.source == Source::Dev)
            running[key.substr(devKey("").size())] = std::move(plugin);
        else if (!stored->contains(devKey(key)))
            running.emplace(key, std::move(plugin));
    return running;
}

std::expected<Registry, std::string> Installer::overridden() const
{
    auto stored = loadRegistry(m_folders.registry);
    if (!stored)
        return stored;
    Registry hidden;
    for (auto &[key, plugin] : *stored)
        if (plugin.source != Source::Dev && stored->contains(devKey(key)))
            hidden.emplace(key, std::move(plugin));
    return hidden;
}

std::string Installer::keyOf(std::string_view id) const
{
    const auto stored = loadRegistry(m_folders.registry);
    return stored ? keyIn(*stored, id) : std::string(id);
}

fs::path Installer::codeFolder(std::string_view id) const
{
    if (const auto stored = loadRegistry(m_folders.registry))
        if (const auto dev = stored->find(devKey(id)); dev != stored->end())
            return fromUtf8(dev->second.path);
    return m_folders.plugins / fromUtf8(id);
}

fs::path Installer::dataFolder(std::string_view id) const
{
    return m_folders.data / fromUtf8(keyOf(id));
}

fs::path Installer::cacheFolder(std::string_view id) const
{
    return m_folders.cache / fromUtf8(keyOf(id));
}

std::string Installer::secretPrefix(std::string_view id) const
{
    return (keyOf(id).starts_with('.') ? "plugin-dev/" : "plugin/") + std::string(id) + "/";
}

std::expected<InstallReview, InstallRefusal> Installer::reviewDev(const fs::path &folder) const
{
    using Kind = InstallRefusal::Kind;
    auto files = readPluginFolder(folder);
    if (!files)
        return std::unexpected(InstallRefusal{Kind::Package, files.error(), {}, {}});
    auto package = openPackage(std::move(*files), m_apiVersion);
    if (!package)
        return std::unexpected(InstallRefusal{Kind::Package, package.error(), {}, {}});
    const auto stored = loadRegistry(m_folders.registry);
    if (!stored)
        return std::unexpected(InstallRefusal{Kind::Registry, {}, {}, stored.error()});
    InstallReview review{std::move(*package), Change::Install, {}, std::nullopt, std::nullopt, false, Source::Dev};
    if (const auto loaded = stored->find(devKey(review.package.manifest.id)); loaded != stored->end()) {
        review.change = Change::Reinstall;
        review.installedVersion = loaded->second.version;
    }
    return review;
}

std::expected<void, std::string> Installer::installDev(const InstallReview &review, const fs::path &folder)
{
    if (review.source != Source::Dev)
        return std::unexpected("not a dev plugin review");
    auto stored = loadRegistry(m_folders.registry);
    if (!stored)
        return std::unexpected(stored.error());
    const Manifest &manifest = review.package.manifest;
    const std::string key = devKey(manifest.id);
    InstalledPlugin entry{manifest.version, true, std::nullopt, {}, api::Json::object(), Source::Dev};
    entry.autoUpdate = false;
    std::error_code error;
    entry.path = utf8(fs::absolute(folder, error).lexically_normal());
    entry.accepted = manifestText(review.package);
    const auto existing = stored->find(key);
    if (existing != stored->end()) {
        entry.enabled = existing->second.enabled;
        keepChoices(entry, existing->second, manifest);
    } else {
        fs::remove_all(m_folders.cache / fromUtf8(key), error);
    }
    fs::create_directories(m_folders.data / fromUtf8(key), error);
    if (error)
        return failed("cannot create", m_folders.data / fromUtf8(key), error);
    (*stored)[key] = std::move(entry);
    if (!saveRegistry(m_folders.registry, *stored))
        return failed("cannot write", m_folders.registry);
    return {};
}

std::expected<Manifest, std::string> Installer::acceptedManifest(std::string_view id) const
{
    const auto stored = loadRegistry(m_folders.registry);
    if (!stored)
        return std::unexpected(stored.error());
    const auto dev = stored->find(devKey(id));
    if (dev == stored->end())
        return std::unexpected("no dev plugin " + std::string(id));
    auto manifest = parseManifest(dev->second.accepted, m_apiVersion);
    if (!manifest)
        return std::unexpected("the manifest accepted for " + std::string(id) + " no longer reads");
    return std::move(*manifest);
}

std::expected<InstallReview, InstallRefusal> Installer::open(std::vector<PackageFile> files) const
{
    using Kind = InstallRefusal::Kind;
    auto package = openPackage(std::move(files), m_apiVersion, m_contentChecks);
    if (!package)
        return std::unexpected(InstallRefusal{Kind::Package, package.error(), {}, {}});
    auto registry = loadRegistry(m_folders.registry);
    if (!registry)
        return std::unexpected(InstallRefusal{Kind::Registry, {}, {}, registry.error()});

    InstallReview review{std::move(*package), Change::Install, {}, std::nullopt, std::nullopt, false};
    std::optional<InstalledPlugin> installed;
    if (const auto it = registry->find(review.package.manifest.id); it != registry->end()) {
        installed = it->second;
        review.installedVersion = installed->version;
        review.pinned = installed->key;
    }
    review.change = changeFrom(installed, review.package.manifest.version);
    return review;
}

std::expected<InstallReview, InstallRefusal> Installer::review(std::span<const std::byte> packageBytes,
                                                               std::vector<PackageFile> files,
                                                               std::optional<std::string_view> signature) const
{
    using Kind = InstallRefusal::Kind;
    auto opened = open(std::move(files));
    if (!opened)
        return opened;
    InstallReview &review = *opened;
    const Manifest &manifest = review.package.manifest;
    if (signature) {
        std::optional<minisign::Refusal> refusal;
        for (const auto &candidate : {review.pinned, manifest.publicKey}) {
            if (!candidate)
                continue;
            const auto verified = minisign::verify(packageBytes, *signature, std::span(&*candidate, 1));
            if (verified) {
                review.signer = verified->key;
                break;
            }
            refusal = verified.error();
            if (refusal != minisign::Refusal::UntrustedKey)
                break;
        }
        if (!review.signer) {
            if (!refusal)
                return std::unexpected(InstallRefusal{Kind::SignedWithoutKey, {}, {}, {}});
            return std::unexpected(InstallRefusal{Kind::Signature, {}, *refusal, {}});
        }
    }
    review.needsRetrust = needsRetrust(review.signer, review.pinned);
    return opened;
}

std::expected<InstallReview, InstallRefusal> Installer::reviewListed(std::vector<PackageFile> files, const Listing &listing,
                                                                     const ListedVersion &listed, bool allowDowngrade) const
{
    auto opened = open(std::move(files));
    if (!opened)
        return opened;
    InstallReview &review = *opened;
    const auto refused = [](std::string detail) {
        return std::unexpected(InstallRefusal{InstallRefusal::Kind::Listing, {}, {}, std::move(detail)});
    };
    if (auto problem = listedManifestProblem(listing, listed, review.package.manifest, review.pinned))
        return refused(std::move(*problem));
    if (review.change == Change::Downgrade && !allowDowngrade)
        return refused("version " + listed.version + " is older than the installed " + review.installedVersion);
    review.signer = listing.publicKey;
    review.source = Source::Marketplace;
    return opened;
}

std::expected<void, std::string> Installer::install(const InstallReview &review, bool retrusted)
{
    if (review.source == Source::Dev)
        return std::unexpected("a dev plugin is loaded, not installed");
    auto registry = loadRegistry(m_folders.registry);
    if (!registry)
        return std::unexpected(registry.error());
    const Manifest &manifest = review.package.manifest;
    const auto existing = registry->find(manifest.id);
    const std::optional<minisign::PublicKey> pinned =
        existing == registry->end() ? std::nullopt : existing->second.key;
    if (needsRetrust(review.signer, pinned) && !retrusted)
        return std::unexpected("the signing key changed; trust the new key to install");

    std::error_code error;
    fs::create_directories(m_folders.plugins, error);
    if (error)
        return failed("cannot create", m_folders.plugins, error);
    const fs::path staging = m_folders.plugins / (".staging-" + manifest.id);
    fs::remove_all(staging, error);
    if (auto written = writeFiles(staging, review.package.files); !written) {
        fs::remove_all(staging, error);
        return written;
    }
    const bool otherVersion = existing != registry->end() && existing->second.version != manifest.version;
    const fs::path previous = previousFolder(manifest.id);
    if (auto swapped = swapIn(staging, m_folders.plugins / manifest.id, m_folders.plugins / (".old-" + manifest.id),
                              otherVersion ? std::optional(previous) : std::nullopt);
        !swapped) {
        fs::remove_all(staging, error);
        return swapped;
    }
    if (existing == registry->end())
        fs::remove_all(previous, error);
    fs::remove_all(m_folders.cache / manifest.id, error);
    fs::create_directories(m_folders.data / manifest.id, error);
    if (error)
        return failed("cannot create", m_folders.data / manifest.id, error);

    InstalledPlugin entry{manifest.version, true, review.signer, {}, api::Json::object(), review.source};
    for (const auto &[id, plugin] : *registry)
        entry.installed = std::max(entry.installed, plugin.installed);
    ++entry.installed;
    if (existing != registry->end()) {
        const InstalledPlugin &old = existing->second;
        entry.installed = old.installed;
        entry.enabled = old.enabled || old.revoked.has_value();
        entry.autoUpdate = old.autoUpdate;
        entry.trustToolMarks = old.trustToolMarks;
        entry.skip = old.skip == manifest.version ? std::string() : old.skip;
        entry.previous = otherVersion ? old.version : old.previous;
        entry.held = compareVersions(old.held, manifest.version) > 0 ? old.held : std::string();
        keepChoices(entry, old, manifest);
    }
    (*registry)[manifest.id] = std::move(entry);
    if (!saveRegistry(m_folders.registry, *registry))
        return failed("cannot write", m_folders.registry);
    return {};
}

fs::path Installer::previousFolder(std::string_view id) const
{
    return m_folders.plugins / ".previous" / fromUtf8(id);
}

std::expected<std::string, std::string> Installer::rollBack(std::string_view id, bool skipLeft)
{
    auto registry = loadRegistry(m_folders.registry);
    if (!registry)
        return std::unexpected(registry.error());
    const auto it = registry->find(std::string(id));
    if (it == registry->end())
        return std::unexpected("not installed: " + std::string(id));
    InstalledPlugin &entry = it->second;
    const fs::path previous = previousFolder(id);
    std::error_code error;
    if (entry.previous.empty() || !fs::is_directory(previous, error))
        return std::unexpected("no earlier version of " + std::string(id) + " is kept");
    const fs::path swapping = m_folders.plugins / (".rollback-" + std::string(id));
    fs::remove_all(swapping, error);
    fs::rename(previous, swapping, error);
    if (error)
        return failed("cannot move aside", previous, error);
    if (auto swapped = swapIn(swapping, m_folders.plugins / fromUtf8(id), m_folders.plugins / (".old-" + std::string(id)), previous);
        !swapped) {
        std::error_code ignored;
        fs::rename(swapping, previous, ignored);
        return std::unexpected(swapped.error());
    }
    fs::remove_all(m_folders.cache / fromUtf8(id), error);
    std::string left = entry.version;
    std::swap(entry.version, entry.previous);
    entry.skip = skipLeft ? left : std::string();
    if (!saveRegistry(m_folders.registry, *registry))
        return failed("cannot write", m_folders.registry);
    return left;
}

std::expected<void, std::string> Installer::change(std::string_view id, const std::function<void(InstalledPlugin &)> &change)
{
    auto registry = loadRegistry(m_folders.registry);
    if (!registry)
        return std::unexpected(registry.error());
    const auto it = registry->find(keyIn(*registry, id));
    if (it == registry->end())
        return std::unexpected("not installed: " + std::string(id));
    change(it->second);
    if (!saveRegistry(m_folders.registry, *registry))
        return failed("cannot write", m_folders.registry);
    return {};
}

std::expected<void, std::string> Installer::edit(std::string_view id, const std::function<void(InstalledPlugin &)> &change)
{
    return this->change(id, change);
}

std::expected<void, std::string> Installer::setEnabled(std::string_view id, bool enabled)
{
    return change(id, [&](InstalledPlugin &plugin) { plugin.enabled = enabled; });
}

std::expected<Manifest, std::string> Installer::installedManifest(std::string_view id) const
{
    return manifestIn(codeFolder(id), id);
}

std::expected<Manifest, std::string> Installer::previousManifest(std::string_view id) const
{
    return manifestIn(previousFolder(id), id);
}

std::expected<Manifest, std::string> Installer::manifestIn(const fs::path &folder, std::string_view id) const
{
    const fs::path file = folder / std::string(kManifestName);
    std::ifstream in(file, std::ios::binary);
    std::stringstream text;
    text << in.rdbuf();
    if (!in)
        return std::unexpected("cannot read " + std::string(kManifestName) + " of " + std::string(id));
    auto manifest = parseManifest(text.str(), m_apiVersion);
    if (!manifest || manifest->id != id)
        return std::unexpected("the installed " + std::string(kManifestName) + " of " + std::string(id) + " is broken");
    localizeIn(*manifest, folder, m_locale);
    return std::move(*manifest);
}

std::expected<api::Json, std::string> Installer::catalog(std::string_view id) const
{
    return catalogIn(codeFolder(id), m_locale);
}

std::expected<void, std::string> Installer::setSetting(std::string_view id, std::string_view setting,
                                                       const api::Json &value)
{
    auto manifest = installedManifest(id);
    if (!manifest)
        return std::unexpected(manifest.error());
    const auto declared = std::ranges::find(manifest->settings, setting, &Setting::id);
    if (declared == manifest->settings.end())
        return std::unexpected("\xE2\x80\x9C" + std::string(setting) + "\xE2\x80\x9D isn't a setting of " + std::string(id));
    if (declared->secret())
        return std::unexpected("\xE2\x80\x9C" + std::string(setting) + "\xE2\x80\x9D is kept in the system keychain");
    if (auto refused = settingRefusal(*declared, value))
        return std::unexpected(*refused);
    return change(id, [&](InstalledPlugin &plugin) { plugin.settings[setting] = value; });
}

std::expected<void, std::string> Installer::setGrant(std::string_view id, std::string_view request, std::optional<FileGrant> grant)
{
    auto manifest = installedManifest(id);
    if (!manifest)
        return std::unexpected(manifest.error());
    const auto &requests = manifest->permissions.files;
    const auto asked = std::ranges::find(requests, request, &FileGrantRequest::id);
    if (asked == requests.end())
        return std::unexpected("\xE2\x80\x9C" + std::string(request) + "\xE2\x80\x9D isn't a folder " + std::string(id) + " asks for");
    return change(id, [&](InstalledPlugin &plugin) {
        if (grant) {
            grant->writable = grant->writable && asked->writable;
            plugin.grants[std::string(request)] = std::move(*grant);
        } else {
            plugin.grants.erase(std::string(request));
        }
    });
}

std::expected<void, std::string> Installer::uninstall(std::string_view id, bool removeData)
{
    auto registry = loadRegistry(m_folders.registry);
    if (!registry)
        return std::unexpected(registry.error());
    const auto it = registry->find(keyIn(*registry, id));
    if (it == registry->end())
        return std::unexpected("not installed: " + std::string(id));
    std::error_code error;
    if (it->second.source == Source::Dev) {
        fs::remove_all(m_folders.cache / fromUtf8(it->first), error);
        if (removeData)
            fs::remove_all(m_folders.data / fromUtf8(it->first), error);
        registry->erase(it);
        if (!saveRegistry(m_folders.registry, *registry))
            return failed("cannot write", m_folders.registry);
        return {};
    }
    const fs::path folder = m_folders.plugins / fromUtf8(id);
    fs::remove_all(folder, error);
    if (error)
        return failed("cannot remove", folder, error);
    fs::remove_all(m_folders.cache / fromUtf8(id), error);
    fs::remove_all(previousFolder(id), error);
    if (removeData) {
        fs::remove_all(m_folders.data / fromUtf8(id), error);
        if (error)
            return failed("cannot remove", m_folders.data / fromUtf8(id), error);
    }
    registry->erase(it);
    if (!saveRegistry(m_folders.registry, *registry))
        return failed("cannot write", m_folders.registry);
    return {};
}

}
