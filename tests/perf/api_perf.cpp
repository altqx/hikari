#include "perf_harness.h"

#include "hikari/api/folder_skills.h"
#include "hikari/plugins/manifest.h"
#include "hikari/plugins/manifest_text.h"

#include <algorithm>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <initializer_list>
#include <iostream>
#include <string>
#include <string_view>
#include <vector>

using namespace hikari;

namespace {

namespace fs = std::filesystem;

struct TempDir {
    fs::path path;
    explicit TempDir(std::string_view tag) : path(fs::temp_directory_path() / ("hikari-api-perf-" + std::string(tag)))
    {
        fs::remove_all(path);
        fs::create_directories(path);
    }
    ~TempDir()
    {
        std::error_code ec;
        fs::remove_all(path, ec);
    }
};

void writeFile(const fs::path &file, std::string_view text)
{
    fs::create_directories(file.parent_path());
    std::ofstream out(file, std::ios::binary);
    out.write(text.data(), static_cast<std::streamsize>(text.size()));
}

constexpr std::string_view kBenchManifest =
    R"({"id": "com.example.bench", "name": "%name%", "description": "%desc%", "version": "1.0.0", "api": 1,
        "main": "main.lua", "authors": ["Bench"],
        "contributes": {"commands": [{"id": "run", "title": "%cmd%"}]}})";

}

int main(int argc, char **argv)
{
    std::vector<std::string> args(argv + 1, argv + argc);
    const auto pass = perf::takePassOptions(args);
    if (!pass || args.size() != 2) {
        std::cerr << "usage: hikari_api_perf <report.json> <reference-hosts.json> [--heap-pass] [--only WORKLOAD]\n";
        return 2;
    }
    const auto wants = [&](std::initializer_list<std::string_view> workloads) {
        return std::ranges::any_of(workloads, [&](std::string_view w) { return pass->wants(w); });
    };

    std::vector<perf::BenchmarkResult> results;

    if (wants({"api.catalog.read.20_plugins"})) {
        TempDir dir("catalogs");
        std::vector<fs::path> folders;
        for (int i = 0; i < 20; ++i) {
            const fs::path pluginDir = dir.path / ("plugin-" + std::to_string(i));
            writeFile(pluginDir / "i18n" / "en.json",
                      R"({"name": "Bench", "desc": "Benchmark plugin", "cmd": "Run bench"})");
            writeFile(pluginDir / "i18n" / "pl.json", R"({"name": "Test", "cmd": "Uruchom"})");
            writeFile(pluginDir / "i18n" / "pl_PL.json", R"({"desc": "Wtyczka testowa"})");
            folders.push_back(pluginDir);
        }
        const auto base = plugins::parseManifest(kBenchManifest, 1);
        if (!base)
            std::abort();
        results.push_back(perf::run({"api.catalog.read.20_plugins", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         for (const fs::path &folder : folders) {
                                             plugins::Manifest copy = *base;
                                             plugins::localizeIn(copy, folder, "pl_PL");
                                             if (copy.name != "Test")
                                                 std::abort();
                                         }
                                     }},
                                    *pass));
    }

    if (wants({"api.skills.read.skill_md", "api.skills.read.nested_file"})) {
        TempDir dir("skills-read");
        const fs::path mine = dir.path / "mine";
        const fs::path project = dir.path / "project";
        const fs::path skill = project / ".hikari" / "skills" / "bench-skill";
        writeFile(skill / "SKILL.md", "---\ndescription: Bench skill.\n---\nBody text.\n");
        for (int d = 0; d < 9; ++d)
            for (int f = 0; f < 10; ++f)
                writeFile(skill / ("d" + std::to_string(d)) / ("f" + std::to_string(f) + ".md"),
                          "Reference text " + std::to_string(d * 10 + f));
        const api::SkillTiers tiers(mine);
        const api::FolderSkills folder(api::SkillTiers::projectFolder(project), api::SkillOrigin::Project);

        if (wants({"api.skills.read.skill_md"}))
            results.push_back(perf::run({"api.skills.read.skill_md", 5, 200, perf::kWarmWarmup,
                                         [&] {
                                             for (int i = 0; i < 20; ++i) {
                                                 const auto got = tiers.read(project, "bench-skill", "SKILL.md", 256 * 1024 + 1);
                                                 if (!got || got->empty())
                                                     std::abort();
                                             }
                                         }},
                                        *pass));

        if (wants({"api.skills.read.nested_file"}))
            results.push_back(perf::run({"api.skills.read.nested_file", 5, 200, perf::kWarmWarmup,
                                         [&] {
                                             for (int i = 0; i < 20; ++i) {
                                                 const auto got = folder.read("bench-skill", "d0/f0.md", 256 * 1024 + 1);
                                                 if (!got || got->empty())
                                                     std::abort();
                                             }
                                         }},
                                        *pass));
    }

    if (wants({"api.skills.list.20_skills"})) {
        TempDir dir("skills-list");
        for (int s = 0; s < 20; ++s) {
            const fs::path skill = dir.path / ("skill-" + std::to_string(100 + s));
            writeFile(skill / "SKILL.md", "---\ndescription: Listed skill.\n---\n");
            for (int f = 0; f < 50; ++f)
                writeFile(skill / "refs" / ("doc-" + std::to_string(100 + f) + ".md"), "doc");
        }
        const api::FolderSkills folder(dir.path);
        results.push_back(perf::run({"api.skills.list.20_skills", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         if (folder.skills().size() != 20u)
                                             std::abort();
                                     }},
                                    *pass));
    }

    if (results.empty()) {
        std::cerr << "hikari_api_perf: no workload named " << pass->only << "\n";
        return 2;
    }

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, args[1]);
    if (!perf::writeReport(args[0], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p95 per run (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p95Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%\n";
    }
    return 0;
}
