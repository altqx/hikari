#include "perf_harness.h"

#include "../api/legacy_base64.h"
#include "hikari/api/base64.h"
#include "hikari/backends/process_metrics.h"

#include <algorithm>
#include <cstdint>
#include <cstdlib>
#include <initializer_list>
#include <iostream>
#include <string>
#include <string_view>
#include <vector>

using namespace hikari;

namespace {

constexpr std::size_t kPayloadBytes = 4u * 1024 * 1024;

std::string makePayload(std::size_t size)
{
    std::string out(size, '\0');
    std::uint32_t s = 0x17042026u;
    for (char &ch : out) {
        s = s * 1664525u + 1013904223u;
        ch = static_cast<char>(s >> 24);
    }
    return out;
}

}

int main(int argc, char **argv)
{
    std::vector<std::string> args(argv + 1, argv + argc);
    const auto pass = perf::takePassOptions(args);
    if (!pass || args.size() != 2) {
        std::cerr << "usage: hikari_base64_perf <report.json> <reference-hosts.json> [--heap-pass] [--only WORKLOAD]\n";
        return 2;
    }
    const auto wants = [&](std::initializer_list<std::string_view> workloads) {
        return std::ranges::any_of(workloads, [&](std::string_view w) { return pass->wants(w); });
    };

    const std::string raw = makePayload(kPayloadBytes);
    const std::string encoded = api::base64(raw);
    if (encoded != legacy::base64(raw))
        return 1;
    if (api::fromBase64(encoded) != raw || legacy::fromBase64(encoded) != raw)
        return 1;

    std::vector<perf::BenchmarkResult> results;
    if (wants({"api.base64.encode.4m"}))
        results.push_back(perf::run({"api.base64.encode.4m", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         if (api::base64(raw).size() != encoded.size())
                                             std::abort();
                                     }},
                                    *pass));
    if (wants({"api.base64.encode.4m_legacy_cpp"}))
        results.push_back(perf::run({"api.base64.encode.4m_legacy_cpp", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         if (legacy::base64(raw).size() != encoded.size())
                                             std::abort();
                                     }},
                                    *pass));
    if (wants({"api.base64.decode.4m"}))
        results.push_back(perf::run({"api.base64.decode.4m", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         const auto out = api::fromBase64(encoded);
                                         if (!out || out->size() != raw.size())
                                             std::abort();
                                     }},
                                    *pass));
    if (wants({"api.base64.decode.4m_legacy_cpp"}))
        results.push_back(perf::run({"api.base64.decode.4m_legacy_cpp", 5, 200, perf::kWarmWarmup,
                                     [&] {
                                         const auto out = legacy::fromBase64(encoded);
                                         if (!out || out->size() != raw.size())
                                             std::abort();
                                     }},
                                    *pass));

    if (results.empty()) {
        std::cerr << "hikari_base64_perf: no workload named " << pass->only << "\n";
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
