#include "operations.h"

#include "hikari/api/schema.h"

#include <cstdio>
#include <filesystem>
#include <cstdlib>

namespace hikari::api {

namespace {

GrantedFolder projectFolder(const std::string &root, bool staged)
{
    const std::size_t slash = root.find_last_of("/\\");
    return {std::string(kProjectFolderHandle), slash == std::string::npos ? root : root.substr(slash + 1), root, staged};
}

}

std::string_view accessName(Access access)
{
    return access == Access::Read ? "read" : "write";
}

std::unexpected<Error> fail(std::string_view code, std::string message, Json data)
{
    return std::unexpected(Error{std::string(code), std::move(message), std::move(data)});
}

bool Registry::add(Operation operation)
{
    if (find(operation.name))
        return false;
    m_operations.push_back(std::move(operation));
    return true;
}

bool Registry::addEvent(EventType event)
{
    if (findEvent(event.name))
        return false;
    m_events.push_back(std::move(event));
    return true;
}

const EventType *Registry::findEvent(std::string_view name) const
{
    for (const EventType &event : m_events)
        if (event.name == name)
            return &event;
    return nullptr;
}

const Operation *Registry::find(std::string_view name) const
{
    for (const Operation &operation : m_operations)
        if (operation.name == name)
            return &operation;
    return nullptr;
}

namespace detail {

Json schema(std::string_view text)
{
    auto parsed = Json::parse(text);
    if (!parsed) {
        std::fprintf(stderr, "hikari_api: bad schema at %zu: %s\n", parsed.error().offset, parsed.error().message.c_str());
        std::abort();
    }
    return std::move(*parsed);
}

Handler now(SyncHandler handler)
{
    return [handler = std::move(handler)](const Context &context, const Json &params, Reply reply) {
        reply(handler(context, params));
    };
}

}

const Registry &Api::registry()
{
    static const Registry registry = [] {
        Registry r;
        detail::addDefinitions(r);
        detail::addDocumentOperations(r);
        detail::addApplicationOperations(r);
        detail::addWriteOperations(r);
        detail::addMediaOperations(r);
        detail::addFileOperations(r);
        detail::addSkillOperations(r);
        detail::addAutomationOperations(r);
        detail::addTranslationOperations(r);
        detail::addNodeOperations(r);
        detail::addEffectsOperations(r);
        detail::addPluginOperations(r);
        detail::addFormatOperations(r);
        detail::addTypesetOperations(r);
        detail::addProjectOperations(r);
        detail::addVcsOperations(r);
        detail::addPresenceOperations(r);
        detail::addKaraokeOperations(r);
        detail::addMarkOperations(r);
        detail::addProblemOperations(r);
        detail::addProgramOperations(r);
        detail::addEvents(r);
        return r;
    }();
    return registry;
}

const GrantedFile *Context::findFile(std::string_view handle) const
{
    if (fileIndex) {
        const auto it = fileIndex->find(handle);
        return it != fileIndex->end() && it->second < files.size() ? &files[it->second] : nullptr;
    }
    for (const GrantedFile &granted : files)
        if (granted.handle == handle)
            return &granted;
    return nullptr;
}

void Api::call(const Caller &caller, std::string_view name, const Json &params, Reply reply)
{
    const Registry &operations = registry();
    const Operation *operation = operations.find(name);
    if (!operation) {
        reply(fail(errors::kUnknownOperation, "No operation is named \"" + std::string(name) + "\".",
                   Json::object({{"operation", Json(name)}})));
        return;
    }
    const Json given = params.isNull() ? Json::object() : params;
    if (auto failure = validate(operation->params, given, operations.defs())) {
        reply(fail(errors::kInvalidParams, "Parameter " + (failure->path.empty() ? "object" : failure->path) + ": " +
                                                failure->message + ".",
                   Json::object({{"pointer", Json(failure->path)}})));
        return;
    }
    const auto grantsIt = m_callerGrants.find(caller.id);
    const std::span<const GrantedFile> files =
        grantsIt != m_callerGrants.end() ? std::span<const GrantedFile>(grantsIt->second.files)
                                         : std::span<const GrantedFile>{};
    const auto *fileIndex = grantsIt != m_callerGrants.end() ? &grantsIt->second.fileByHandle : nullptr;
    std::vector<GrantedFolder> foldersWithProject;
    std::span<const GrantedFolder> folders;
    if (caller.reviewed && !caller.project.empty()) {
        if (grantsIt != m_callerGrants.end())
            foldersWithProject = grantsIt->second.folders;
        foldersWithProject.push_back(projectFolder(caller.project, m_host.review != nullptr));
        folders = foldersWithProject;
    } else if (grantsIt != m_callerGrants.end()) {
        folders = grantsIt->second.folders;
    }
    const Context context{m_host, caller, files, folders,
                          [this, &caller](const std::string &path, bool writable) { return grantFile(caller.id, path, writable); },
                          &m_groups, fileIndex};
    if (operation->access == Access::Read) {
        operation->handler(context, given, std::move(reply));
        return;
    }
    if (m_writing) {
        reply(fail(errors::kBusy, "Another write is applying; try again after it.", Json::object()));
        return;
    }
    m_writing = true;
    m_writingCaller = caller.id;
    operation->handler(context, given, [this, id = caller.id, reply = std::move(reply)](Result result) {
        m_writing = false;
        m_writingCaller.clear();
        if (m_host.documents)
            m_groups.wrote(id, *m_host.documents);
        reply(std::move(result));
    });
}

void Api::endGroup(const std::string &callerId)
{
    if (m_host.documents)
        m_groups.end(callerId, *m_host.documents);
}

std::string Api::grantFile(const std::string &callerId, const std::string &path, bool writable)
{
    CallerGrants &grants = m_callerGrants[callerId];
    if (const auto it = grants.fileByPath.find(path); it != grants.fileByPath.end()) {
        GrantedFile &file = grants.files[it->second];
        file.writable = writable;
        return file.handle;
    }
    const std::size_t slash = path.find_last_of("/\\");
    const std::size_t index = grants.files.size();
    GrantedFile file{"f" + std::to_string(m_nextGrant++), slash == std::string::npos ? path : path.substr(slash + 1),
                     path, writable};
    grants.fileByPath.emplace(file.path, index);
    grants.fileByHandle.emplace(file.handle, index);
    std::string handle = file.handle;
    grants.files.push_back(std::move(file));
    return handle;
}

std::string Api::grantFolder(const std::string &callerId, const std::string &path, bool writable)
{
    CallerGrants &grants = m_callerGrants[callerId];
    if (const auto it = grants.folderByPath.find(path); it != grants.folderByPath.end()) {
        GrantedFolder &folder = grants.folders[it->second];
        folder.writable = writable;
        return folder.handle;
    }
    const std::size_t slash = path.find_last_of("/\\");
    const std::size_t index = grants.folders.size();
    GrantedFolder folder{"d" + std::to_string(m_nextGrant++), slash == std::string::npos ? path : path.substr(slash + 1),
                         path, writable};
    grants.folderByPath.emplace(folder.path, index);
    grants.folderByHandle.emplace(folder.handle, index);
    std::string handle = folder.handle;
    grants.folders.push_back(std::move(folder));
    return handle;
}

void Api::revokeFiles(const std::string &callerId)
{
    m_callerGrants.erase(callerId);
}

std::optional<std::string> Api::writeTarget(const Caller &caller, const Json &params) const
{
    if (const Json *file = params.find("file"); file && file->isString())
        return grantedPath(caller.id, file->asString());
    const Json *folder = params.find("folder"), *path = params.find("path");
    if (!folder || !folder->isString() || !path || !path->isString())
        return std::nullopt;
    std::optional<std::string> root;
    if (caller.reviewed && !caller.project.empty() && folder->asString() == kProjectFolderHandle)
        root = caller.project;
    if (const auto it = m_callerGrants.find(caller.id); it != m_callerGrants.end())
        if (const auto found = it->second.folderByHandle.find(folder->asString()); found != it->second.folderByHandle.end())
            root = it->second.folders[found->second].path;
    if (!root)
        return std::nullopt;
    const auto u8 = [](const std::string &s) { return std::filesystem::path(std::u8string(s.begin(), s.end())); };
    const std::u8string joined = (u8(*root) / u8(path->asString())).lexically_normal().u8string();
    return std::string(joined.begin(), joined.end());
}

std::optional<std::string> Api::grantedPath(const std::string &callerId, std::string_view handle) const
{
    const auto it = m_callerGrants.find(callerId);
    if (it == m_callerGrants.end())
        return std::nullopt;
    const auto found = it->second.fileByHandle.find(handle);
    return found != it->second.fileByHandle.end() ? std::optional(it->second.files[found->second].path) : std::nullopt;
}

}
