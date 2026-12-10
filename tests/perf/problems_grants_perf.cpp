#include "perf_harness.h"

#include "hikari/api/api.h"
#include "hikari/core/ass_load.h"

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <initializer_list>
#include <iostream>
#include <memory>
#include <string>
#include <string_view>
#include <vector>

using namespace hikari;

namespace {

std::vector<std::byte> generateScript(int lines)
{
    std::string s = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n"
                    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    s.reserve(static_cast<std::size_t>(lines) * 80);
    char buf[160];
    for (int i = 0; i < lines; ++i) {
        std::snprintf(buf, sizeof buf, "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Line %d\n", i);
        s += buf;
    }
    std::vector<std::byte> out(s.size());
    std::memcpy(out.data(), s.data(), s.size());
    return out;
}

class SingleDocHost final : public api::DocumentHost {
public:
    explicit SingleDocHost(core::Document doc) : m_session(std::move(doc))
    {
        m_id = m_workspace.add("bench.ass");
    }

    application::DocumentId id() const { return m_id; }
    const application::Workspace &workspace() const override { return m_workspace; }
    application::EditSession *session(application::DocumentId document) const override
    {
        return document == m_id ? const_cast<application::EditSession *>(&m_session) : nullptr;
    }
    std::optional<std::string> path(application::DocumentId) const override { return std::nullopt; }
    bool select(application::DocumentId, const application::Selection &) override { return true; }
    void committed(application::DocumentId) override {}

private:
    application::EditSession m_session;
    application::Workspace m_workspace;
    application::DocumentId m_id;
};

api::Result callSync(api::Api &api, const api::Caller &caller, std::string_view op, const api::Json &params)
{
    std::optional<api::Result> out;
    api.call(caller, op, params, [&](api::Result r) { out = std::move(r); });
    if (!out)
        std::abort();
    return std::move(*out);
}

}

int main(int argc, char **argv)
{
    std::vector<std::string> args(argv + 1, argv + argc);
    const auto pass = perf::takePassOptions(args);
    if (!pass || args.size() != 2) {
        std::cerr << "usage: hikari_problems_grants_perf <report.json> <reference-hosts.json> [--heap-pass] [--only WORKLOAD]\n";
        return 2;
    }
    const auto wants = [&](std::initializer_list<std::string_view> workloads) {
        return std::ranges::any_of(workloads, [&](std::string_view w) { return pass->wants(w); });
    };

    std::vector<perf::BenchmarkResult> results;
    const api::Caller caller{"plugin:bench", "Bench", true};

    if (wants({"api.problems.list.5k_filtered", "api.problems.list.50k_small"})) {
        const core::Document doc = core::loadAss(generateScript(50'000)).document;
        const auto lines = doc.lines();

        if (wants({"api.problems.list.5k_filtered"})) {
            SingleDocHost docs(doc);
            application::Problems problems;
            std::vector<application::Problem> batch;
            batch.reserve(5'000);
            api::Json filterLines = api::Json::array();
            for (std::size_t i = 0; i < 5'000; ++i) {
                const core::LineRecord *line = lines[i * 10];
                batch.push_back(application::Problem{
                    .line = line->id,
                    .field = application::ProblemField::Text,
                    .from = 0,
                    .to = 4,
                    .severity = application::ProblemSeverity::Warning,
                    .message = "Check wording on line",
                    .code = "W001",
                    .fixes = {},
                    .against = line->text,
                });
                filterLines.push(api::Json(line->id.value));
            }
            if (!problems.set("plugin:bench", "bench", "Bench", docs.id(), "default", std::move(batch)))
                std::abort();
            api::Api api(api::Host{.documents = &docs, .problems = &problems});
            api::Json params = api::Json::object();
            params["lines"] = std::move(filterLines);

            results.push_back(perf::run({"api.problems.list.5k_filtered", 5, 200, perf::kWarmWarmup,
                                         [&] {
                                             const auto res = callSync(api, caller, "problems.list", params);
                                             if (!res || res->find("problems")->asArray().size() != 5'000u)
                                                 std::abort();
                                         }},
                                        *pass));
        }

        if (wants({"api.problems.list.50k_small"})) {
            SingleDocHost docs(doc);
            application::Problems problems;
            std::vector<application::Problem> batch;
            for (std::size_t i = 0; i < 10; ++i) {
                const core::LineRecord *line = lines[i * 100];
                batch.push_back(application::Problem{
                    .line = line->id,
                    .field = application::ProblemField::Text,
                    .from = 0,
                    .to = 4,
                    .severity = application::ProblemSeverity::Warning,
                    .message = "Check",
                    .code = "W001",
                    .fixes = {},
                    .against = line->text,
                });
            }
            if (!problems.set("plugin:bench", "bench", "Bench", docs.id(), "default", std::move(batch)))
                std::abort();
            api::Api api(api::Host{.documents = &docs, .problems = &problems});
            const api::Json empty = api::Json::object();

            results.push_back(perf::run({"api.problems.list.50k_small", 5, 200, perf::kWarmWarmup,
                                         [&] {
                                             const auto res = callSync(api, caller, "problems.list", empty);
                                             if (!res || res->find("problems")->asArray().size() != 10u)
                                                 std::abort();
                                         }},
                                        *pass));
        }
    }

    if (wants({"api.grants.5k.version", "api.grants.5k.lookup_and_regrant"})) {
        api::Api api(api::Host{});
        std::vector<std::string> paths;
        std::vector<std::string> handles;
        paths.reserve(5'000);
        handles.reserve(5'000);
        for (int i = 0; i < 5'000; ++i) {
            paths.push_back("/project/episode/file_" + std::to_string(i) + ".txt");
            handles.push_back(api.grantFile(caller.id, paths.back(), false));
        }
        const api::Json empty = api::Json::object();

        if (wants({"api.grants.5k.version"}))
            results.push_back(perf::run({"api.grants.5k.version", 5, 200, perf::kWarmWarmup,
                                         [&] {
                                             for (int i = 0; i < 50; ++i) {
                                                 const auto res = callSync(api, caller, "api.version", empty);
                                                 if (!res)
                                                     std::abort();
                                             }
                                         }},
                                        *pass));

        if (wants({"api.grants.5k.lookup_and_regrant"}))
            results.push_back(perf::run({"api.grants.5k.lookup_and_regrant", 5, 200, perf::kWarmWarmup,
                                         [&] {
                                             for (std::size_t i = 0; i < 100; ++i) {
                                                 const std::size_t idx = (i * 47) % paths.size();
                                                 if (api.grantFile(caller.id, paths[idx], false) != handles[idx])
                                                     std::abort();
                                                 if (!api.grantedPath(caller.id, handles[idx]))
                                                     std::abort();
                                             }
                                         }},
                                        *pass));
    }

    if (results.empty()) {
        std::cerr << "hikari_problems_grants_perf: no workload named " << pass->only << "\n";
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
