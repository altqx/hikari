#include "perf_harness.h"

#include "hikari/app/analytics.h"
#include "hikari/app/crash_reports.h"
#include "log_controller.h"
#include "settings_store.h"

#include <QElapsedTimer>
#include <QGuiApplication>
#include <QRegularExpression>
#include <QTemporaryDir>

#include <malloc.h>

#include <algorithm>
#include <iostream>
#include <string>
#include <string_view>
#include <vector>

using namespace hikari;

namespace {

constexpr int kFiles = 3;
constexpr int kLines = 10'000;

struct Line {
    std::u8string text;
    std::u8string translation;
};

std::u8string u8(const std::string &s)
{
    return {reinterpret_cast<const char8_t *>(s.data()), s.size()};
}

std::vector<std::vector<Line>> openFiles()
{
    std::vector<std::vector<Line>> files(kFiles);
    for (int f = 0; f < kFiles; ++f)
        for (int i = 0; i < kLines; ++i) {
            const std::string n = std::to_string(f) + "." + std::to_string(i);
            files[f].push_back({u8((i % 4 == 0 ? "{\\an8}" : "") + std::string("Kenta waits at the station, line ") + n),
                                u8("Kenta attend à la gare, ligne " + n)});
        }
    return files;
}

QStringList textsAsTheAppGivesThem(const std::vector<std::vector<Line>> &files)
{
    static const QRegularExpression tags(QStringLiteral("\\{[^}]*\\}"));
    QStringList texts;
    for (const auto &file : files)
        for (const auto &line : file)
            for (const std::u8string *body : {&line.text, &line.translation}) {
                const QString text =
                    QString::fromUtf8(reinterpret_cast<const char *>(body->data()), qsizetype(body->size()));
                texts << text;
                if (const QString plain = QString(text).remove(tags); plain != text)
                    texts << plain;
            }
    return texts;
}

void notice(ui::LogController &log, int i)
{
    log.notice(ui::LogController::Warning, QStringLiteral("Automation"),
               QStringLiteral("macro printed: Kenta waits at the station, line 1.%1").arg(i % kLines),
               QStringLiteral("details line one\ndetails line two"));
}

double usedMiB()
{
#if defined(__GLIBC__)
    return static_cast<double>(mallinfo2().uordblks) / 1048576.0;
#else
    return -1;
#endif
}

}

int main(int argc, char **argv)
{
    const std::string_view mode = argc == 4 ? argv[3] : "";
    if (argc != 4 || (mode != "keyed" && mode != "unkeyed")) {
        std::cerr << "usage: hikari_scrub_perf <report.json> <reference-hosts.json> keyed|unkeyed\n";
        return 2;
    }
    QGuiApplication app(argc, argv);
    QTemporaryDir dir;
    ui::SettingsStore settings;
    app::Analytics::Config analyticsConfig;
    analyticsConfig.queueFile = dir.filePath(QStringLiteral("analytics-queue.json"));
    app::Analytics analytics(settings, analyticsConfig);
    ui::LogController log;
    app::CrashReports::Config config;
    config.crashRecord = dir.filePath(QStringLiteral("crash-record.txt"));
    config.freezeRecord = dir.filePath(QStringLiteral("hang-record.txt"));
    config.pendingFile = dir.filePath(QStringLiteral("crash-report.json"));
    config.logTail = dir.filePath(QStringLiteral("log-tail.txt"));
    app::CrashReports reports(settings, analytics, log, config);

    const auto files = openFiles();
    const auto names = [] {
        return QStringList{QStringLiteral("Episode 01.ass"), QStringLiteral("Episode 02.ass"),
                           QStringLiteral("Episode 03.ass")};
    };
    const auto texts = [&files] { return textsAsTheAppGivesThem(files); };
    const double baseline = usedMiB();
    if (mode == "keyed")
        reports.setKnown(names, texts, [] { return app::report::Scrubber::TextsKey{1, 1, 0, 2, 1, 0, 3, 1, 0}; });
    else
        reports.setKnown(names, texts);

    std::vector<double> hundred;
    for (int i = 0; i < 100; ++i) {
        QElapsedTimer took;
        took.start();
        notice(log, i);
        hundred.push_back(double(took.nsecsElapsed()) / 1e3);
    }
    const double heldMiB = usedMiB() - baseline;
    std::ranges::sort(hundred);
    if (reports.logTail().join(u'\n').contains(QStringLiteral("Kenta waits")))
        return 1;

    int i = 0;
    auto result = perf::run({"app.crash_reports.notice_3x10k_lines_" + std::string(mode), 5, 200, perf::kWarmWarmup,
                             [&] { notice(log, i++); }});
    result.observations["hundredNoticesTotalMs"] = [&] {
        double sum = 0;
        for (double us : hundred)
            sum += us;
        return sum / 1e3;
    }();
    result.observations["hundredNoticesP50Us"] = perf::nearestRank(hundred, 50);
    result.observations["hundredNoticesP95Us"] = perf::nearestRank(hundred, 95);
    result.observations["heapHeldBetweenNoticesMiB"] = heldMiB;

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, argv[2]);
    if (!perf::writeReport(argv[1], host, calibrated, {result}))
        return 1;
    std::cout << result.name << ": p95 per run (us):";
    for (const auto &s : result.runs)
        std::cout << ' ' << s.p95Us;
    std::cout << "  spread " << result.p95SpreadPercent << "%";
    for (const auto &[key, value] : result.observations)
        std::cout << "  " << key << " " << value;
    std::cout << "\n" << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
