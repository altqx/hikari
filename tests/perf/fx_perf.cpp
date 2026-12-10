#include "perf_harness.h"

#include "automation_services_qt.h"
#include "hikari/application/edit_session.h"
#include "hikari/application/visual_text_on_path.h"
#include "hikari/application/visual_tools.h"
#include "hikari/application/visual_view.h"
#include "hikari/core/ass_load.h"

#include <QGuiApplication>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <memory>
#include <optional>
#include <string>
#include <vector>

using namespace hikari;
using namespace hikari::application;
using namespace hikari::application::visual;

namespace {

std::vector<std::string> sampleStyle()
{
    return {"Default", "DejaVu Sans", "40", "&H00FFFFFF", "&H000000FF", "&H00000000", "&H00000000",
            "0",       "0",           "0",  "0",          "100",        "100",        "0",
            "0",       "1",           "2",  "0",          "2",          "10",         "10",
            "10",      "1"};
}

std::vector<std::string> sampleSyllables(int count)
{
    static constexpr const char *kParts[] = {"ka",  "ra",  "o",    "ke",  "hi",  "ka",  "ri",  "sub",
                                             "no",  "de",  "ef",   "fe",  "ct",  "sha", "pe",  "path",
                                             "mi",  "ra",  "i",    "to",  "ki",  "me",  "gu",  "ru"};
    std::vector<std::string> out;
    out.reserve(static_cast<std::size_t>(count));
    for (int i = 0; i < count; ++i)
        out.push_back(std::string(kParts[i % 24]) + std::to_string(i % 100));
    return out;
}

class CountingMeasure : public TextMeasurePort {
public:
    explicit CountingMeasure(TextMeasurePort &inner) : m_inner(inner) {}
    mutable std::uint64_t calls = 0;

    std::optional<TextExtents> measure(const std::vector<std::string> &style, const std::string &text) override
    {
        ++calls;
        return m_inner.measure(style, text);
    }

private:
    TextMeasurePort &m_inner;
};

class PathHost : public VisualHost {
public:
    VideoView v;
    std::unique_ptr<EditSession> s;
    std::optional<Gesture> g;
    BatchPicker picker;
    ui::QtTextMeasurePort qtMeasure;
    mutable CountingMeasure measurer{qtMeasure};
    LegacyTimebase frames;

    const VideoView &view() const override { return v; }
    const EditSession *session() const override { return s.get(); }
    std::optional<core::LineId> activeLine() const override { return s ? s->selection().active : std::nullopt; }
    std::vector<core::LineId> batchTargets() const override { return s ? picker.targets(*s) : std::vector<core::LineId>{}; }
    std::expected<Gesture *, CommandRefusal> beginGesture(std::vector<core::LineId> targets, std::string history) override
    {
        if (!s || g)
            return std::unexpected(CommandRefusal::Invalid);
        auto r = Gesture::begin(*s, std::move(targets), std::move(history));
        if (!r)
            return std::unexpected(r.error());
        g.emplace(std::move(*r));
        return &*g;
    }
    Gesture *gesture() override { return g ? &*g : nullptr; }
    std::expected<void, CommandRefusal> commitGesture() override
    {
        auto r = g->commit(*s);
        g.reset();
        return r;
    }
    void cancelGesture() override { g.reset(); }
    std::pair<int, int> measureLabel(std::u16string_view text) const override
    {
        return {7 * static_cast<int>(text.size()), 14};
    }
    void toolChanged() override {}
    LegacyTimebase timebase() const override { return frames; }
    TextMeasurePort *textMeasure() const override { return &measurer; }
    void bell() override {}
    void notice(std::u16string_view) override {}
};

core::Document textOnPathDocument()
{
    const std::string text =
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
        "MarginR, MarginV, Encoding\n"
        "Style: Default,DejaVu Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,"
        "10,1\n\n"
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,"
        "{\\clip(m 100 360 b 360 120 820 600 1160 360)}"
        "This sixty character karaoke line tests text on path moves!!\n";
    std::vector<std::byte> bytes(text.size());
    std::memcpy(bytes.data(), text.data(), text.size());
    return core::loadAss(bytes).document;
}

}

int main(int argc, char **argv)
{
    QGuiApplication app(argc, argv);
    std::vector<std::string> args(argv + 1, argv + argc);
    const auto pass = perf::takePassOptions(args);
    if (!pass || args.size() != 2) {
        std::cerr << "usage: hikari_fx_perf [--heap-pass] [--only NAME] <report.json> <reference-hosts.json>\n";
        return 2;
    }

    const auto style = sampleStyle();
    const auto syllables = sampleSyllables(1'000);
    std::vector<perf::BenchmarkResult> results;

    if (pass->wants("fx.text_measure.1k_syllables")) {
        ui::QtTextMeasurePort port;
        double sink = 0;
        results.push_back(perf::run(
            {"fx.text_measure.1k_syllables", 5, 200, perf::kWarmWarmup, [&] {
                 for (int rep = 0; rep < 2; ++rep)
                     for (const auto &syl : syllables)
                         if (const auto e = port.measure(style, syl))
                             sink += e->width;
             }},
            *pass));
        results.back().observations["sink"] = sink > 0 ? 1.0 : 0.0;
    }

    if (pass->wants("fx.text_measure.many_1k_syllables")) {
        ui::QtTextMeasurePort port;
        double sink = 0;
        results.push_back(perf::run(
            {"fx.text_measure.many_1k_syllables", 5, 200, perf::kWarmWarmup, [&] {
                 for (int rep = 0; rep < 2; ++rep)
                     for (const auto &e : port.measureMany(style, syllables))
                         if (e)
                             sink += e->width;
             }},
            *pass));
        results.back().observations["sink"] = sink > 0 ? 1.0 : 0.0;
    }

    if (pass->wants("fx.text_on_path.100_moves")) {
        PathHost host;
        host.s = std::make_unique<EditSession>(textOnPathDocument());
        host.v.setClient(1280, 720, 0);
        host.v.setScript(1280, 720);
        host.v.open({1280, 720, 1, 1});
        Selection sel;
        sel.active = host.s->document().lines().front()->id;
        sel.selected = {*sel.active};
        host.s->setSelection(sel);
        TextOnPathTool tool;
        tool.selected(host);
        if (!tool.setOption("mode0", 1, host))
            return 1;
        std::uint64_t ops = 0;
        std::uint64_t measureCalls = 0;
        auto r = perf::run(
            {"fx.text_on_path.100_moves", 5, 200, perf::kWarmWarmup, [&] {
                 const auto before = host.measurer.calls;
                 for (int i = 0; i < 50; ++i)
                     tool.pointer({Pointer::Kind::Move, 200 + i * 4, 80}, host);
                 tool.pointer({Pointer::Kind::Press, 100, 360, Pointer::Button::Left, true}, host);
                 for (int i = 1; i <= 49; ++i)
                     tool.pointer({Pointer::Kind::Move, 100 + (i % 25) * 2, 360 - (i % 25), Pointer::Button::None, true},
                                  host);
                 tool.pointer({Pointer::Kind::Release, 100, 360, Pointer::Button::Left, false}, host);
                 measureCalls += host.measurer.calls - before;
                 ++ops;
             }},
            *pass);
        r.observations["measureCallsPerOp"] = ops ? double(measureCalls) / double(ops) : 0.0;
        results.push_back(std::move(r));
    }

    const auto host = perf::currentHost();
    const bool calibrated = perf::isCalibrated(host, args[1]);
    if (!perf::writeReport(args[0], host, calibrated, results))
        return 1;
    for (const auto &r : results) {
        std::cout << r.name << ": p50/p95 per run (us):";
        for (const auto &s : r.runs)
            std::cout << ' ' << s.p50Us << '/' << s.p95Us;
        std::cout << "  spread " << r.p95SpreadPercent << "%";
        for (const auto &[key, value] : r.observations)
            std::cout << "  " << key << " " << value;
        std::cout << "\n";
    }
    std::cout << (calibrated ? "calibrated host\n" : "uncalibrated host: observations only\n");
    return 0;
}
