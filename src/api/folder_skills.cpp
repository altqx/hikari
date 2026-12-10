#include "hikari/api/folder_skills.h"

#include "hikari/api/json.h"

#include <algorithm>
#include <fstream>
#include <span>

namespace hikari::api {

namespace fs = std::filesystem;

namespace {

constexpr std::string_view kSkillFile = "SKILL.md";

std::string utf8(const fs::path &path)
{
    const std::u8string text = path.generic_u8string();
    return {reinterpret_cast<const char *>(text.data()), text.size()};
}

fs::path fromUtf8(std::string_view text)
{
    return fs::path(std::u8string(reinterpret_cast<const char8_t *>(text.data()), text.size()));
}

struct NamedEntry {
    fs::directory_entry entry;
    std::string name;
};

std::optional<std::string> readAtMost(const fs::path &path, std::size_t atMost)
{
    std::ifstream in(path, std::ios::binary | std::ios::ate);
    if (!in)
        return std::nullopt;
    const std::streamoff end = in.tellg();
    in.seekg(0, std::ios::beg);
    if (end >= 0) {
        const std::size_t want = std::min<std::size_t>(static_cast<std::size_t>(end), atMost);
        std::string bytes(want, '\0');
        if (want > 0) {
            in.read(bytes.data(), static_cast<std::streamsize>(want));
            bytes.resize(static_cast<std::size_t>(in.gcount()));
        }
        return bytes;
    }
    std::string bytes;
    constexpr std::size_t kChunk = 64 * 1024;
    char buffer[kChunk];
    while (bytes.size() < atMost && in) {
        const std::size_t take = std::min(kChunk, atMost - bytes.size());
        in.read(buffer, static_cast<std::streamsize>(take));
        const std::size_t got = static_cast<std::size_t>(in.gcount());
        if (got == 0)
            break;
        bytes.append(buffer, got);
    }
    return bytes;
}

std::vector<NamedEntry> sortedEntries(const fs::path &dir)
{
    std::vector<NamedEntry> entries;
    std::error_code error;
    for (const fs::directory_entry &entry : fs::directory_iterator(dir, error)) {
        std::string name = utf8(entry.path().filename());
        if (!name.starts_with('.'))
            entries.push_back(NamedEntry{entry, std::move(name)});
    }
    std::sort(entries.begin(), entries.end(), [](const NamedEntry &a, const NamedEntry &b) { return a.name < b.name; });
    return entries;
}

void collect(const fs::path &dir, const std::string &prefix, int depth, std::vector<std::string> &files)
{
    std::error_code error;
    for (const NamedEntry &item : sortedEntries(dir)) {
        if (files.size() >= FolderSkills::kMaxFiles)
            return;
        if (item.entry.is_symlink(error))
            continue;
        if (depth == 0 && item.name == kSkillFile)
            continue;
        const std::string path = prefix.empty() ? item.name : prefix + "/" + item.name;
        if (item.entry.is_regular_file(error))
            files.push_back(path);
        else if (item.entry.is_directory(error) && depth + 1 < FolderSkills::kMaxDepth)
            collect(item.entry.path(), path, depth + 1, files);
    }
}

std::size_t countFiles(const fs::path &dir, int depth)
{
    std::size_t count = 0;
    std::error_code error;
    for (const fs::directory_entry &entry : fs::directory_iterator(dir, error)) {
        if (entry.is_symlink(error))
            continue;
        if (utf8(entry.path().filename()).starts_with('.'))
            continue;
        if (entry.is_regular_file(error))
            ++count;
        else if (entry.is_directory(error) && depth + 1 < FolderSkills::kMaxDepth)
            count += countFiles(entry.path(), depth + 1);
    }
    return count;
}

void countSubtreeBefore(const fs::path &dir, int depth, std::size_t &before)
{
    constexpr std::size_t kOtherCap = FolderSkills::kMaxFiles - 1;
    std::error_code error;
    for (const fs::directory_entry &entry : fs::directory_iterator(dir, error)) {
        if (before >= kOtherCap)
            return;
        if (entry.is_symlink(error))
            continue;
        if (utf8(entry.path().filename()).starts_with('.'))
            continue;
        if (entry.is_regular_file(error))
            ++before;
        else if (entry.is_directory(error) && depth + 1 < FolderSkills::kMaxDepth)
            countSubtreeBefore(entry.path(), depth + 1, before);
    }
}

bool validSkillDir(const fs::path &dir)
{
    std::error_code error;
    const fs::directory_entry entry(dir, error);
    if (error || entry.is_symlink(error) || !entry.is_directory(error))
        return false;
    const fs::directory_entry skillFile(dir / kSkillFile, error);
    return !error && !skillFile.is_symlink(error) && skillFile.is_regular_file(error);
}

std::optional<std::vector<std::string_view>> splitSkillFile(std::string_view file)
{
    if (file.empty() || !isUtf8(file))
        return std::nullopt;
    std::vector<std::string_view> segments;
    for (std::size_t pos = 0; pos <= file.size();) {
        const std::size_t slash = file.find('/', pos);
        const std::string_view part = slash == std::string_view::npos ? file.substr(pos) : file.substr(pos, slash - pos);
        if (part.empty() || part.starts_with('.') || part.find('\\') != std::string_view::npos ||
            part.find('\0') != std::string_view::npos)
            return std::nullopt;
        segments.push_back(part);
        if (segments.size() > static_cast<std::size_t>(FolderSkills::kMaxDepth))
            return std::nullopt;
        if (slash == std::string_view::npos)
            break;
        pos = slash + 1;
    }
    return segments;
}

bool listedWithinCap(const fs::path &dir, std::span<const std::string_view> segments, int depth, std::size_t &before)
{
    constexpr std::size_t kOtherCap = FolderSkills::kMaxFiles - 1;
    std::error_code error;
    for (const NamedEntry &item : sortedEntries(dir)) {
        if (item.entry.is_symlink(error))
            continue;
        if (depth == 0 && item.name == kSkillFile)
            continue;
        if (item.name < segments[static_cast<std::size_t>(depth)]) {
            if (item.entry.is_regular_file(error)) {
                if (++before >= kOtherCap)
                    return false;
            } else if (item.entry.is_directory(error) && depth + 1 < FolderSkills::kMaxDepth) {
                countSubtreeBefore(item.entry.path(), depth + 1, before);
                if (before >= kOtherCap)
                    return false;
            }
            continue;
        }
        if (item.name != segments[static_cast<std::size_t>(depth)])
            return false;
        if (static_cast<std::size_t>(depth + 1) == segments.size())
            return item.entry.is_regular_file(error) && before < kOtherCap;
        return item.entry.is_directory(error) && listedWithinCap(item.entry.path(), segments, depth + 1, before);
    }
    return false;
}

constexpr std::size_t kMaxSkillMdBytes = 256 * 1024;

bool realFolder(const fs::path &dir)
{
    std::error_code error;
    const fs::directory_entry entry(dir, error);
    return !error && !entry.is_symlink(error) && entry.is_directory(error);
}

}

bool isSkillName(std::string_view name)
{
    if (name.empty() || name.size() > 64 || name.front() == '-' || name.back() == '-')
        return false;
    char previous = 0;
    for (const char c : name) {
        const bool allowed = (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-';
        if (!allowed || (c == '-' && previous == '-'))
            return false;
        previous = c;
    }
    return true;
}

std::optional<SkillFolder> FolderSkills::folder(const fs::path &dir) const
{
    if (!validSkillDir(dir))
        return std::nullopt;
    const std::string name = utf8(dir.filename());
    if (!isSkillName(name))
        return std::nullopt;
    SkillFolder skill{name, {std::string(kSkillFile)}, m_origin};
    collect(dir, {}, 0, skill.files);
    std::sort(skill.files.begin(), skill.files.end());
    return skill;
}

bool FolderSkills::offers(std::string_view skill) const
{
    const auto text = read(skill, kSkillFile, kMaxSkillMdBytes + 1);
    return text && text->size() <= kMaxSkillMdBytes && isUtf8(*text) &&
           checkSkill(skill, *text).problem == SkillProblem::None;
}

std::vector<SkillFolder> FolderSkills::skills() const
{
    std::vector<SkillFolder> found;
    for (const NamedEntry &item : sortedEntries(m_root)) {
        if (found.size() >= kMaxSkills)
            break;
        if (auto skill = folder(item.entry.path()))
            found.push_back(std::move(*skill));
    }
    return found;
}

std::vector<SkillReport> FolderSkills::report() const
{
    std::vector<SkillReport> out;
    std::size_t offered = 0;
    std::error_code error;
    for (const NamedEntry &item : sortedEntries(m_root)) {
        if (offered >= kMaxSkills)
            break;
        if (item.entry.is_symlink(error) || !item.entry.is_directory(error))
            continue;
        SkillReport report{item.name, m_origin, {}, 0, 0};
        const auto skill = isSkillName(report.folder) ? folder(item.entry.path()) : std::nullopt;
        if (!isSkillName(report.folder)) {
            report.check.problem = SkillProblem::NotASkillName;
        } else if (!skill) {
            report.check.problem = SkillProblem::NoSkillFile;
        } else {
            const auto text = readAtMost(item.entry.path() / kSkillFile, kMaxSkillMdBytes + 1);
            report.check = !text || text->size() > kMaxSkillMdBytes || !isUtf8(*text)
                               ? SkillCheck{SkillProblem::NotText, {}, {}}
                               : checkSkill(report.folder, *text);
            report.files = skill->files.size();
            report.found = countFiles(item.entry.path(), 0);
            ++offered;
        }
        out.push_back(std::move(report));
    }
    return out;
}

std::optional<std::string> FolderSkills::read(std::string_view skill, std::string_view file, std::size_t atMost) const
{
    if (!isSkillName(skill))
        return std::nullopt;
    const fs::path dir = m_root / fromUtf8(skill);
    if (!validSkillDir(dir))
        return std::nullopt;
    if (file == kSkillFile)
        return readAtMost(dir / kSkillFile, atMost);
    const auto segments = splitSkillFile(file);
    if (!segments)
        return std::nullopt;
    std::error_code error;
    fs::path target = dir;
    for (std::size_t i = 0; i < segments->size(); ++i) {
        target /= fromUtf8((*segments)[i]);
        const fs::directory_entry entry(target, error);
        if (error || entry.is_symlink(error))
            return std::nullopt;
        const bool isLast = i + 1 == segments->size();
        if (isLast ? !entry.is_regular_file(error) : !entry.is_directory(error))
            return std::nullopt;
    }
    std::size_t before = 0;
    if (!listedWithinCap(dir, *segments, 0, before))
        return std::nullopt;
    return readAtMost(target, atMost);
}

fs::path SkillTiers::projectFolder(const fs::path &project)
{
    return project / ".hikari" / "skills";
}

std::optional<FolderSkills> SkillTiers::projectSkills(const fs::path &project) const
{
    if (project.empty() || !realFolder(project / ".hikari") || !realFolder(projectFolder(project)))
        return std::nullopt;
    return FolderSkills(projectFolder(project), SkillOrigin::Project);
}

std::vector<SkillReport> SkillTiers::report(const fs::path &project) const
{
    const auto tier = projectSkills(project);
    std::vector<SkillReport> out = tier ? tier->report() : std::vector<SkillReport>();
    std::vector<SkillReport> mine = m_mine.report();
    out.insert(out.end(), std::make_move_iterator(mine.begin()), std::make_move_iterator(mine.end()));
    return out;
}

std::vector<SkillFolder> SkillTiers::skills(const fs::path &project) const
{
    std::vector<SkillFolder> found = m_mine.skills();
    if (const auto tier = projectSkills(project)) {
        std::vector<SkillFolder> ours = tier->skills();
        std::erase_if(ours, [&](const SkillFolder &s) { return !tier->offers(s.name); });
        std::erase_if(found, [&](const SkillFolder &mine) {
            return std::any_of(ours.begin(), ours.end(), [&](const SkillFolder &s) { return s.name == mine.name; });
        });
        found.insert(found.end(), std::make_move_iterator(ours.begin()), std::make_move_iterator(ours.end()));
        std::sort(found.begin(), found.end(), [](const SkillFolder &a, const SkillFolder &b) { return a.name < b.name; });
    }
    return found;
}

std::optional<std::string> SkillTiers::read(const fs::path &project, std::string_view skill, std::string_view file,
                                            std::size_t atMost) const
{
    if (const auto tier = projectSkills(project); tier && tier->offers(skill))
        return tier->read(skill, file, atMost);
    return m_mine.read(skill, file, atMost);
}

}
