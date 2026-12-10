#include "legacy_motion_data.h"

#include "hikari/application/motion_data.h"

#include <gtest/gtest.h>

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <fstream>
#include <map>
#include <random>
#include <sstream>
#include <string>
#include <string_view>
#include <vector>

namespace {

namespace app = hikari::application;

std::u8string widen(std::string_view text)
{
    return {reinterpret_cast<const char8_t *>(text.data()), text.size()};
}

std::string narrow(std::u8string_view text)
{
    return {reinterpret_cast<const char *>(text.data()), text.size()};
}

std::string fromHex(const std::string &hex)
{
    std::string out;
    if (hex == "-")
        return out;
    for (std::size_t i = 0; i + 1 < hex.size(); i += 2)
        out.push_back(static_cast<char>(std::stoul(hex.substr(i, 2), nullptr, 16)));
    return out;
}

std::string toHex(std::string_view bytes)
{
    std::string out;
    char pair[3];
    for (const unsigned char c : bytes) {
        std::snprintf(pair, sizeof pair, "%02x", c);
        out += pair;
    }
    return out.empty() ? "-" : out;
}

// What a reader made of a file: "-" when it refused it, else the writer's text for the track it read.
std::string verdict(const std::optional<app::MotionTrack> &track,
                    std::u8string (*write)(const app::MotionTrack &))
{
    return track ? toHex(narrow(write(*track))) : "-";
}

struct Golden {
    std::string input, verdict;
};

// One file per line: input-hex verdict-hex, recorded from the C++ reader and writer before the Rust port.
std::vector<Golden> goldens()
{
    std::ifstream file(HIKARI_MOTION_DATA_GOLDENS);
    std::vector<Golden> out;
    std::string line;
    while (std::getline(file, line)) {
        if (line.empty() || line.front() == '#')
            continue;
        std::istringstream fields(line);
        Golden golden;
        fields >> golden.input >> golden.verdict;
        out.push_back(golden);
    }
    return out;
}

bool sameValue(double a, double b)
{
    return std::isnan(a) ? std::isnan(b) && std::signbit(a) == std::signbit(b)
                         : a == b && std::signbit(a) == std::signbit(b);
}

bool sameValues(const std::vector<double> &a, const std::vector<double> &b)
{
    if (a.size() != b.size())
        return false;
    for (std::size_t i = 0; i < a.size(); ++i)
        if (!sameValue(a[i], b[i]))
            return false;
    return true;
}

bool sameTrack(const std::optional<app::MotionTrack> &a, const std::optional<app::MotionTrack> &b)
{
    if (!a || !b)
        return !a && !b;
    return sameValues(a->x, b->x) && sameValues(a->y, b->y) && sameValues(a->scaleX, b->scaleX) &&
           sameValues(a->scaleY, b->scaleY) && sameValues(a->rotation, b->rotation) && sameValue(a->fps, b->fps) &&
           a->width == b->width && a->height == b->height;
}

// The inputs on which the Rust port means to differ, each named in the PR. The random files below never
// reach the first three, so a difference they find is new.
enum class Divergence { SizeThatIsNoInt, FixedFieldOver159Chars, ShortPair, NonFiniteSpelling };

const char *nameOf(Divergence d)
{
    switch (d) {
    case Divergence::SizeThatIsNoInt: return "SizeThatIsNoInt";
    case Divergence::FixedFieldOver159Chars: return "FixedFieldOver159Chars";
    case Divergence::ShortPair: return "ShortPair";
    case Divergence::NonFiniteSpelling: return "NonFiniteSpelling";
    }
    return "?";
}

bool anyRow(const app::MotionTrack &t, bool (*test)(double))
{
    for (const auto *values : {&t.x, &t.y, &t.scaleX, &t.scaleY, &t.rotation})
        for (const double v : *values)
            if (test(v))
                return true;
    return false;
}

// Why the legacy writer may not be run on, or compared for, this track; nullopt when it must match.
std::optional<Divergence> writerDivergence(const app::MotionTrack &t)
{
    if (t.y.size() < t.x.size() || t.scaleY.size() < t.scaleX.size())
        return Divergence::ShortPair;
    if (anyRow(t, [](double v) { return std::isfinite(v) && std::fabs(v) >= 1e100; }))
        return Divergence::FixedFieldOver159Chars;
#ifdef _WIN32
    if (!std::isfinite(t.fps) || anyRow(t, [](double v) { return !std::isfinite(v); }))
        return Divergence::NonFiniteSpelling;
#endif
    return std::nullopt;
}

// An After Effects file with its sections, rows and settings shuffled and their tokens drawn from what
// from_chars and the section rules treat differently. The source size is always one from_chars reads to
// an int or refuses outright, so the legacy reader never meets SizeThatIsNoInt.
std::string randomFile(std::mt19937 &random)
{
    static const char *const headers[] = {"Adobe After Effects 6.0 Keyframe Data",
                                          "\xef\xbb\xbf" "Adobe After Effects 6.0 Keyframe Data",
                                          "x Adobe After Effects 6.0 Keyframe Data y",
                                          "Adobe After Effects 7.0 Keyframe Data", ""};
    static const char *const sizes[] = {"1920", "1280", "720.9", "0", "-5", "0.5", "abc", "", "1e3", "+640",
                                        "2147483647"};
    static const char *const labels[] = {"Units Per Second", "Source Width", "Source Height", "source  WIDTH",
                                         "Source Pixel Aspect Ratio", "Units"};
    static const char *const sections[] = {"Position", "Scale", "Rotation", "position", " Position",
                                           "End of Keyframe Data", "Mask"};
    static const char *const goodTokens[] = {"0", "1", "-1", "1.5", "-0", "1e3", "1e-3", "nan", "-nan", "inf", "-INF",
                                             "Infinity", "nan(1)", ".5", "1.", "007", "4.9e-324", "0.0078125", "1e20",
                                             "-123456.123456789"};
    static const char *const badTokens[] = {"1e400", "1e-400", "+1", ".", "abc", "0x1", "\xff", "1e"};
    const auto pick = [&](const auto &list) { return std::string(list[random() % std::size(list)]); };
    const auto goodToken = [&] {
        if (random() % 2)
            return pick(goodTokens);
        char text[40];
        std::uniform_real_distribution<double> spread(-5000, 5000);
        std::snprintf(text, sizeof text, "%.*g", static_cast<int>(random() % 17) + 1, spread(random));
        return std::string(text);
    };
    const auto anyToken = [&] { return random() % 3 ? goodToken() : pick(badTokens); };
    const auto newline = [&] { return std::string(random() % 4 == 0 ? "\r\n" : random() % 8 == 0 ? "\r" : "\n"); };
    const auto blank = [&] { return std::string(random() % 2 ? "\t" : random() % 2 ? " " : "\t "); };

    if (random() % 2 == 0) {
        std::string out = (random() % 5 == 0 ? newline() : std::string()) +
                          headers[random() % 3] + newline() +
                          blank() + "Units Per Second" + blank() + (random() % 6 ? goodToken() : pick(badTokens)) + newline() +
                          blank() + (random() % 4 ? "Source Width" : "SOURCE  width") + blank() +
                          sizes[random() % 3] + newline() +
                          blank() + "Source Height" + blank() + sizes[random() % 3] + newline();
        const int frames = static_cast<int>(random() % 4) + 1;
        const char *order[3] = {"Position", "Scale", "Rotation"};
        std::shuffle(order, order + 3, random);
        for (const char *sec : order) {
            out += sec + newline();
            if (random() % 2)
                out += blank() + "Frame" + blank() + "X" + blank() + "Y" + newline();
            for (int f = 0; f < frames; ++f) {
                const auto v = [&] { return random() % 20 ? goodToken() : pick(badTokens); };
                out += blank() + (random() % 8 ? std::to_string(f) : goodToken()) + blank() + v();
                if (std::string_view(sec) == "Position")
                    out += blank() + v() + (random() % 2 ? blank() + v() : std::string());
                else if (std::string_view(sec) == "Scale" && random() % 4)
                    out += blank() + (random() % 5 ? v() : pick(badTokens));
                out += newline();
            }
        }
        if (random() % 2)
            out += "End of Keyframe Data" + newline();
        return out;
    }

    std::string out = pick(headers) + newline();
    const int settings = static_cast<int>(random() % 5);
    for (int i = 0; i < settings; ++i) {
        const std::string label = pick(labels);
        const bool size = label.find("Width") != std::string::npos || label.find("WIDTH") != std::string::npos ||
                          label.find("Height") != std::string::npos;
        out += blank() + label + blank() + (size ? pick(sizes) : anyToken()) + newline();
    }
    if (random() % 4)
        out += "\tSource Width\t1920\n\tSource Height\t1080\n";
    const int blocks = static_cast<int>(random() % 5);
    for (int b = 0; b < blocks; ++b) {
        out += pick(sections) + newline();
        const int rows = static_cast<int>(random() % 4);
        for (int r = 0; r < rows; ++r) {
            out += blank() + (random() % 6 ? std::to_string(r) : anyToken());
            const int columns = static_cast<int>(random() % 4);
            for (int c = 0; c < columns; ++c)
                out += blank() + (random() % 5 ? anyToken() : std::string("12.5"));
            out += newline();
            if (random() % 10 == 0)
                out += newline();
        }
    }
    return out;
}

}

TEST(MotionDataOracle, BothReadersAndWritersGiveTheGoldensAsRecorded)
{
    const auto all = goldens();
    ASSERT_GE(all.size(), 40u);
    for (const Golden &golden : all) {
        const std::u8string input = widen(fromHex(golden.input));
        const auto legacy = hikari::legacy::parseMotionData(input);
        if (!legacy || !writerDivergence(*legacy))
            EXPECT_EQ(verdict(legacy, hikari::legacy::writeMotionData), golden.verdict) << golden.input;
        EXPECT_EQ(verdict(app::parseMotionData(input), app::writeMotionData), golden.verdict) << golden.input;
    }
}

// Prints the legacy verdict of each golden input; run once with --gtest_also_run_disabled_tests to record them.
TEST(MotionDataOracle, DISABLED_RecordGoldens)
{
    for (const Golden &golden : goldens())
        std::printf("%s %s\n", golden.input.c_str(),
                    verdict(hikari::legacy::parseMotionData(widen(fromHex(golden.input))), hikari::legacy::writeMotionData)
                        .c_str());
}

TEST(MotionDataOracle, RandomFilesReadAndWriteAlike)
{
    std::mt19937 random(1690);
    int differing = 0, read = 0;
    std::map<std::string, int> skipped;
    for (int i = 0; i < 20'000; ++i) {
        const std::u8string file = widen(randomFile(random));
        const auto legacy = hikari::legacy::parseMotionData(file);
        const auto port = app::parseMotionData(file);
        if (!sameTrack(legacy, port)) {
            if (++differing <= 5)
                ADD_FAILURE() << "reads differ on " << ::testing::PrintToString(narrow(file));
            continue;
        }
        if (!legacy)
            continue;
        ++read;
        if (const auto why = writerDivergence(*legacy)) {
            ++skipped[nameOf(*why)];
            continue;
        }
        if (hikari::legacy::writeMotionData(*legacy) != app::writeMotionData(*legacy) && ++differing <= 5)
            ADD_FAILURE() << "writes differ on " << ::testing::PrintToString(narrow(file));
    }
    EXPECT_EQ(differing, 0);
    EXPECT_GT(read, 1'000);
    for (const auto &[name, count] : skipped)
        RecordProperty(name, count);
    EXPECT_EQ(skipped.count("ShortPair") + skipped.count("FixedFieldOver159Chars"), 0u);
}

TEST(MotionDataOracle, WritesOfTracksTheReaderCannotMakeAlike)
{
    app::MotionTrack track;
    track.x = {0.0078125, -0.0, 1234567.25, -1e-7, 99999999.9999995};
    track.y = {1e15, -2.5, 0.0234375, 5e-324, -1e99};
    track.scaleX = track.x;
    track.scaleY = track.y;
    track.rotation = {359.9999995, -720, 0.1, 1e-6, 0.5};
    for (const double fps : {23.976, 29.97002997002997, 0.0, -0.0, 1e-5, 0.0001, 999999.5, 1234567.0, 1e100}) {
        track.fps = fps;
        track.width = fps > 1 ? 1920 : -3;
        track.height = 1080;
        ASSERT_FALSE(writerDivergence(track));
        EXPECT_EQ(narrow(app::writeMotionData(track)), narrow(hikari::legacy::writeMotionData(track))) << fps;
    }
}

TEST(MotionDataDivergence, SizeThatIsNoInt)
{
    for (const char *size : {"nan", "-nan", "inf", "Infinity", "2147483648", "1e10"}) {
        const std::string text = std::string("Adobe After Effects 6.0 Keyframe Data\n\tSource Width\t") + size +
                                 "\n\tSource Height\t1080\nPosition\n\t0\t1\t2\nScale\n\t0\t100\nRotation\n\t0\t0\n";
        EXPECT_FALSE(app::parseMotionData(widen(text))) << size;
    }
}

TEST(MotionDataDivergence, FixedFieldOver159Chars)
{
    app::MotionTrack track;
    track.x = {1e200};
    track.y = {-1e150};
    track.scaleX = track.scaleY = track.rotation = {100};
    track.width = 640;
    track.height = 480;
    ASSERT_EQ(writerDivergence(track), Divergence::FixedFieldOver159Chars);
    const std::string text = narrow(app::writeMotionData(track));
    const std::string rows = text.substr(text.find("Z pixels\n") + 9);
    EXPECT_GT(rows.find('\n'), 159u);
    const auto back = app::parseMotionData(widen(text));
    ASSERT_TRUE(back);
    EXPECT_EQ(back->x, track.x);
    EXPECT_EQ(back->y, track.y);
}

TEST(MotionDataDivergence, ShortPair)
{
    app::MotionTrack track;
    track.x = {1, 2, 3};
    track.y = {4};
    track.scaleX = {100, 100};
    track.rotation = {0, 0, 0};
    ASSERT_EQ(writerDivergence(track), Divergence::ShortPair);
    const std::string text = narrow(app::writeMotionData(track));
    EXPECT_NE(text.find("Z pixels\n\t0\t1.000000\t4.000000\t0\n\nScale"), std::string::npos);
    EXPECT_NE(text.find("Z percent\n\nRotation"), std::string::npos);
}

TEST(MotionDataDivergence, NonFiniteValuesSurviveAWriteAndARead)
{
    app::MotionTrack track;
    track.x = {NAN, 1};
    track.y = {-NAN, 2};
    track.scaleX = {INFINITY, 100};
    track.scaleY = {100, -INFINITY};
    track.rotation = {0, NAN};
    track.fps = INFINITY;
    track.width = 640;
    track.height = 480;
    const std::string text = narrow(app::writeMotionData(track));
    EXPECT_NE(text.find("\t0\tnan\t-nan\t0\n"), std::string::npos) << text;
    EXPECT_NE(text.find("Units Per Second\tinf\n"), std::string::npos) << text;
    const auto back = app::parseMotionData(widen(text));
    ASSERT_TRUE(back);
    EXPECT_TRUE(sameTrack(back, track));
#ifndef _WIN32
    EXPECT_EQ(text, narrow(hikari::legacy::writeMotionData(track)));
#endif
}
