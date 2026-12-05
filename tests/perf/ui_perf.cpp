#include "perf_harness.h"

#include "line_grid.h"
#include "line_table_model.h"
#include "shell_controller.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/workspace.h"
#include "hikari/core/ass_load.h"

#include <QGuiApplication>
#include <QImage>
#include <QPainter>

#include <cstdio>
#include <cstring>
#include <iostream>
#include <optional>
#include <string>

using namespace hikari;

namespace {

constexpr std::size_t kCommitsBeforeNewHistory = 50;

}

int main(int argc, char **argv)
{
    QGuiApplication app(argc, argv);
    if (argc < 3)
        return 2;
    std::string s = "[Events]\n";
    char buf[160];
    for (int i = 0; i < 50'000; ++i) {
        std::snprintf(buf, sizeof buf, "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}line %d{\\i0} text\n", i);
        s += buf;
    }
    std::vector<std::byte> bytes(s.size());
    std::memcpy(bytes.data(), s.data(), s.size());
    ui::LineTableModel model;
    model.setDocument(core::loadAss(bytes).document);
    ui::LineGrid grid;
    grid.setSize(QSizeF(1280, 720));
    grid.setModel(&model);
    QImage frame(1280, 720, QImage::Format_ARGB32_Premultiplied);
    double y = 0;
    std::vector<perf::BenchmarkResult> results;
    results.push_back(perf::run({"ui.grid_paint.50k_lines.1280x720", 5, 200, perf::kWarmWarmup, [&] {
        y = y > 900'000 ? 0 : y + 4'321;
        grid.setContentY(y);
        QPainter painter(&frame);
        grid.paint(&painter);
    }}));
    ui::LineFilterModel shown;
    shown.setLineModel(&model);
    shown.setPredicate([](const core::LineRecord &line) { return line.visibility != core::LineVisibility::Hidden; });
    application::Selection all, one;
    for (int row = 0; row < model.rowCount(); ++row)
        all.selected.insert(*model.lineAt(row));
    one.active = *model.lineAt(0);
    one.selected.insert(*one.active);
    bool selectAll = false;
    results.push_back(perf::run({"ui.grid_filter.select_all_toggle.50k_lines", 5, 200, perf::kWarmWarmup, [&] {
        selectAll = !selectAll;
        model.setSelection(selectAll ? all : one, one.active);
    }}));
    bool marks = false;
    results.push_back(perf::run({"ui.grid_filter.run_marks_toggle.50k_lines", 5, 200, perf::kWarmWarmup, [&] {
        marks = !marks;
        model.setRunMarks(marks);
    }}));
    if (shown.rowCount() != model.rowCount())
        return 1;

    application::Workspace workspace;
    workspace.add("perf");
    ui::ShellController shell(workspace);
    const core::Document document = core::loadAss(bytes).document;
    std::vector<core::LineId> spread;
    for (const auto *line : document.lines())
        spread.push_back(line->id);
    std::optional<application::EditSession> session;
    std::size_t commits = 0;
    results.push_back(perf::run({"ui.grid_model.commit_one_line.50k", 5, 200, perf::kWarmWarmup,
                                 [&] {
                                     shell.refresh(&session->document(), nullptr);
                                     shell.setDraft(session->draftRecord());
                                     shell.setSelection(session->selection());
                                 },
                                 [&] {
                                     if (commits % kCommitsBeforeNewHistory == 0) {
                                         session.emplace(document);
                                         shell.refresh(&session->document(), nullptr);
                                     }
                                     const core::LineId line = spread[commits * 7'919 % spread.size()];
                                     const std::string number = std::to_string(commits++);
                                     session->setSelection({line, {line}});
                                     if (!session->editDraftText(line, u8"Edit " + std::u8string(number.begin(), number.end())) ||
                                         !session->commitDraft())
                                         std::abort();
                                 }}));
    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, argv[2]);
    if (!perf::writeReport(argv[1], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p95 per run (us):";
        for (const auto &st : r.runs)
            std::cout << ' ' << st.p95Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%\n";
    }
    return 0;
}
