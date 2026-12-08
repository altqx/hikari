#include "legacy_keyframe_files.h"

#include "hikari/application/keyframe_files.h"

#include <gtest/gtest.h>

#include <fstream>
#include <random>
#include <sstream>
#include <string>
#include <string_view>
#include <vector>

namespace {

struct Golden {
    std::string input;
    std::vector<int> frames;
};

std::string fromHex(const std::string &hex)
{
    std::string out;
    if (hex == "-")
        return out;
    for (std::size_t i = 0; i + 1 < hex.size(); i += 2)
        out.push_back(static_cast<char>(std::stoul(hex.substr(i, 2), nullptr, 16)));
    return out;
}

// One input per line: input-hex frames (comma-separated; "-" for none).
std::vector<Golden> goldens()
{
    std::ifstream file(HIKARI_KEYFRAMES_GOLDENS);
    std::vector<Golden> out;
    std::string line;
    while (std::getline(file, line)) {
        if (line.empty() || line.front() == '#')
            continue;
        std::istringstream fields(line);
        std::string input, frames;
        fields >> input >> frames;
        Golden golden{fromHex(input), {}};
        if (frames != "-") {
            std::istringstream list(frames);
            for (std::string n; std::getline(list, n, ',');)
                golden.frames.push_back(std::stoi(n));
        }
        out.push_back(std::move(golden));
    }
    return out;
}

// Keyframe-file-like text: a header, then lines of the formats' tokens, numbers and stray bytes.
std::string randomFile(std::mt19937 &random)
{
    static const char *const headers[] = {"# keyframe format v1", "# XviD 2pass stat file",
                                          "# ffmpeg 2-pass log file, using xvid codec",
                                          "# avconv 2-pass log file, using xvid codec", "##map version 2",
                                          "#options: preset=x", "# keyframe format v2", ""};
    static const std::string_view tokens[] = {"i",   "p",      "b",      "I",      "P",          "B",
                                              "type:", "type:I", "type:p", "type:b", "in:3 out:3 ", "IPB",
                                              "IP",  "fps ",   "23.976", " ",      "\t",         "\v",
                                              "\f",  "\r",     "-",      "+",      "abc",        "#",
                                              std::string_view("\0", 1), "\xc3\xa9"};
    std::string out = headers[random() % std::size(headers)];
    const int lines = static_cast<int>(random() % 30);
    for (int l = 0; l < lines; ++l) {
        out += random() % 3 == 0 ? "\r\n" : "\n";
        const int pieces = static_cast<int>(random() % 4);
        for (int k = 0; k < pieces; ++k) {
            switch (random() % 3) {
            case 0: out += std::to_string(static_cast<int>(random() % 2'000'000'000) - 1'000'000'000) + ' '; break;
            case 1: out.push_back("\x01\x7f\x80\xff:!"[random() % 6]); break;
            default: out += tokens[random() % std::size(tokens)]; break;
            }
        }
    }
    if (random() % 2)
        out += '\n';
    return out;
}

}

TEST(KeyframesOracle, BothParsersReadTheGoldensAsRecorded)
{
    const auto all = goldens();
    ASSERT_EQ(all.size(), 26u);
    for (const Golden &golden : all) {
        EXPECT_EQ(hikari::legacy::parseKeyframes(golden.input), golden.frames);
        EXPECT_EQ(hikari::application::parseKeyframes(golden.input), golden.frames);
    }
}

TEST(KeyframesOracle, RandomFilesReadAlike)
{
    std::mt19937 random(1682);
    int differing = 0;
    for (int i = 0; i < 20'000; ++i) {
        const std::string file = randomFile(random);
        if (hikari::legacy::parseKeyframes(file) != hikari::application::parseKeyframes(file) && ++differing <= 5)
            ADD_FAILURE() << "differs on " << ::testing::PrintToString(file);
    }
    EXPECT_EQ(differing, 0);
}
