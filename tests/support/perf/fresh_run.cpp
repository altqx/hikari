#include "fresh_run.h"

#include <QDir>
#include <QProcess>
#include <QProcessEnvironment>
#include <QString>
#include <QStringList>

#include <cstdio>
#include <fstream>
#include <iostream>
#include <stdexcept>

namespace hikari::perf {

namespace {

std::int64_t steadyNs()
{
    return std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now().time_since_epoch())
        .count();
}

QString qs(const std::string &s)
{
    return QString::fromStdString(s);
}

double mib(std::int64_t bytes)
{
    return static_cast<double>(bytes) / 1048576.0;
}

}

FreshResult runFresh(const FreshSpec &spec)
{
    if (spec.samples < spec.minimumSamples)
        throw std::invalid_argument(spec.name + ": needs " + std::to_string(spec.minimumSamples) + " samples");
    FreshResult result{spec.name, 0, {}, spec.memoryEvent, {}, {}, {}};
    std::vector<std::vector<double>> spans(spec.spans.size());
    std::vector<double> resident, peak, privateBytes;
    QDir().mkpath(qs(spec.traceFolder));
    for (int sample = -spec.primingRuns; sample < spec.samples; ++sample) {
        const FreshCommand command = spec.command(sample);
        const std::string base = spec.traceFolder + "/" + spec.name + "-" + std::to_string(sample);
        const std::string tracePath = base + ".trace";
        QProcess process;
        auto environment = QProcessEnvironment::systemEnvironment();
        for (const auto &[key, value] : command.environment)
            environment.insert(qs(key), qs(value));
        environment.insert(QStringLiteral("HIKARISUB_PERF_TRACE"), qs(tracePath));
        process.setProcessEnvironment(environment);
        process.setProgram(qs(command.program));
        QStringList arguments;
        for (const auto &argument : command.arguments)
            arguments << qs(argument);
        process.setArguments(arguments);
        process.setStandardOutputFile(qs(base + ".log"));
        process.setStandardErrorFile(qs(base + ".log"), QIODevice::Append);
        {
            std::ofstream trace(tracePath, std::ios::binary | std::ios::trunc);
            trace << kSpawnEvent << ' ' << steadyNs() << '\n';
        }
        process.start();
        const bool finished = process.waitForStarted() &&
                              process.waitForFinished(static_cast<int>(spec.timeout.count()));
        if (!finished) {
            process.kill();
            process.waitForFinished();
            std::cerr << spec.name << " sample " << sample << ": timed out or failed to start; see " << base
                      << ".log\n";
            ++result.failures;
            continue;
        }
        if (process.exitStatus() != QProcess::NormalExit || process.exitCode() != 0) {
            std::cerr << spec.name << " sample " << sample << ": exit code " << process.exitCode() << "; see "
                      << base << ".log\n";
            ++result.failures;
            continue;
        }
        if (sample < 0)
            continue;
        const auto trace = readTrace(tracePath);
        std::vector<double> sampleSpans;
        for (const auto &[from, to] : spec.spans) {
            const TraceEvent *start = firstEvent(trace, from);
            const TraceEvent *end = firstEvent(trace, to);
            if (!start || !end)
                break;
            sampleSpans.push_back(static_cast<double>(end->ns - start->ns) / 1e6);
        }
        if (sampleSpans.size() != spec.spans.size()) {
            std::cerr << spec.name << " sample " << sample << ": the trace misses an event; see " << tracePath
                      << "\n";
            ++result.failures;
            continue;
        }
        for (std::size_t i = 0; i < sampleSpans.size(); ++i)
            spans[i].push_back(sampleSpans[i]);
        if (!spec.memoryEvent.empty())
            if (const TraceEvent *memory = firstEvent(trace, "memory." + spec.memoryEvent)) {
                const auto value = [memory](const char *key) {
                    const auto found = memory->values.find(key);
                    return found == memory->values.end() ? std::int64_t{0} : found->second;
                };
                resident.push_back(mib(value("rss")));
                peak.push_back(mib(value("peak")));
                privateBytes.push_back(mib(value("private")));
            }
    }
    for (std::size_t i = 0; i < spec.spans.size(); ++i)
        result.spans.push_back({spec.spans[i].first, spec.spans[i].second, distributionOf(std::move(spans[i]))});
    result.residentMiB = distributionOf(std::move(resident));
    result.peakResidentMiB = distributionOf(std::move(peak));
    result.privateMiB = distributionOf(std::move(privateBytes));
    return result;
}

}
