#include "perf_harness.h"

#include "hikari/api/api.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/problems.h"
#include "hikari/application/workspace.h"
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

core::Document makeDocument(int lines)
{
    std::string s = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
                    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    s.reserve(static_cast<std::size_t>(lines) * 80);
    char buf[256];
    for (int i = 0; i < lines; ++i) {
        const int ms = i * 1000;
        std::snprintf(buf, sizeof buf, "Dialogue: 0,%d:%02d:%02d.00,%d:%02d:%02d.50,Default,,0,0,0,,Line %d\n",
                      ms / 3600000, ms / 60000 % 60, ms / 1000 % 60, (ms + 500) / 3600000, (ms + 500) / 60000 % 60,
                      (ms + 500) / 1000 % 60, i);
        s += buf;
    }
    std::vector<std::byte> bytes(s.size());
    std::memcpy(bytes.data(), s.data(), s.size());
    return core::loadAss(bytes).document;
}

class BenchDocuments final : public api::DocumentHost {
public:
    explicit BenchDocuments(core::Document document) : m_session(std::move(document))
    {
        m_id = m_workspace.add("bench.ass");
        m_workspace.setEditingTarget(m_id);
    }

    const application::Workspace &workspace() const override { return m_workspace; }
    application::EditSession *session(application::DocumentId id) const override
    {
        return id == m_id ? &m_session : nullptr;
    }
    std::optional<std::string> path(application::DocumentId) const override { return std::nullopt; }
    bool select(application::DocumentId, const application::Selection &) override { return false; }
    void committed(application::DocumentId) override {}
    application::DocumentId id() const { return m_id; }

private:
    application::Workspace m_workspace;
    mutable application::EditSession m_session;
    application::DocumentId m_id;
};

}

int main(int argc, char **argv)
{
    std::vector<std::string> args(argv + 1, argv + argc);
    const auto pass = perf::takePassOptions(args);
    if (!pass || args.size() != 2) {
        std::cerr << "usage: hikari_events_problems_perf <report.json> <reference-hosts.json> [--heap-pass] [--only WORKLOAD]\n";
        return 2;
    }
    const auto wants = [&](std::initializer_list<std::string_view> workloads) {
        return std::ranges::any_of(workloads, [&](std::string_view w) { return pass->wants(w); });
    };

    std::vector<perf::BenchmarkResult> results;

    if (wants({"api.events.document_changed.500_history"})) {
        BenchDocuments docs(makeDocument(5'000));
        auto *session = docs.session(docs.id());
        for (int i = 0; i < 450; ++i) {
            const core::LineId lid{static_cast<std::uint64_t>(1 + (i % 100))};
            const std::string text = "Edit " + std::to_string(i);
            if (!session->navigateTo(lid) || !session->editDraftText(lid, std::u8string(text.begin(), text.end())) ||
                !session->commitDraftAs("Edit step " + std::to_string(i)))
                std::abort();
        }
        application::Problems problems;
        std::vector<application::Problem> held;
        for (int i = 0; i < 20; ++i) {
            const core::LineId lid{static_cast<std::uint64_t>(200 + i)};
            const auto *line = session->document().line(lid);
            held.push_back(application::Problem{lid, application::ProblemField::Text, std::nullopt, std::nullopt,
                                                application::ProblemSeverity::Warning, "note", "W1", {}, line->text});
        }
        if (!problems.set("plugin:bench", "bench", "Bench", docs.id(), "default", std::move(held)))
            std::abort();
        problems.refresh(docs.id(), session->document());

        api::Host host;
        host.documents = &docs;
        host.problems = &problems;
        api::Api api(host);
        std::size_t bytesSeen = 0;
        for (int s = 0; s < 3; ++s) {
            api::Caller caller;
            caller.id = "plugin:sub-" + std::to_string(s);
            caller.allDocuments = true;
            api.subscribe(caller, {"document.changed"},
                          [&](const api::Event &event) { bytesSeen += event.data.dump().size(); });
        }
        results.push_back(perf::run({"api.events.document_changed.500_history", 5, 200, perf::kWarmWarmup,
                                     [&] { api.documentChanged(docs.id()); }},
                                    *pass));
        if (bytesSeen == 0)
            std::abort();
    }

    if (wants({"api.problems.refresh.50k"})) {
        core::Document doc = makeDocument(50'000);
        application::Problems problems;
        std::vector<application::Problem> held;
        held.reserve(100);
        for (int i = 0; i < 100; ++i) {
            const core::LineId lid{static_cast<std::uint64_t>(1 + i * 499)};
            const auto *line = doc.line(lid);
            held.push_back(application::Problem{lid, application::ProblemField::Text, std::nullopt, std::nullopt,
                                                application::ProblemSeverity::Warning, "note", "W1", {}, line->text});
        }
        const application::DocumentId id{1};
        if (!problems.set("plugin:bench", "bench", "Bench", id, "default", std::move(held)))
            std::abort();
        problems.refresh(id, doc);
        const core::LineId unrelated{2};
        std::size_t tick = 0;
        results.push_back(perf::run({"api.problems.refresh.50k", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         const std::string s = "Typed " + std::to_string(tick++);
                                         if (!doc.setLineText(unrelated, std::u8string(s.begin(), s.end())))
                                             std::abort();
                                         problems.refresh(id, doc);
                                     }},
                                    *pass));
    }

    if (results.empty()) {
        std::cerr << "hikari_events_problems_perf: no workload named " << pass->only << "\n";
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
