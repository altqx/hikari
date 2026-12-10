#include "legacy_base64.h"

#include "hikari/api/base64.h"

#include <gtest/gtest.h>

#include <cstdint>
#include <random>
#include <string>
#include <string_view>
#include <vector>

namespace {

struct EncodeGolden {
    std::string input;
    std::string encoded;
};

}

TEST(Base64Oracle, EncodeAndDecodeMatchRecordedGoldens)
{
    const std::vector<EncodeGolden> cases{
        {"", ""},
        {"f", "Zg=="},
        {"fo", "Zm8="},
        {"foo", "Zm9v"},
        {"foob", "Zm9vYg=="},
        {"fooba", "Zm9vYmE="},
        {"foobar", "Zm9vYmFy"},
        {std::string("\0", 1), "AA=="},
        {std::string("\0\0", 2), "AAA="},
        {std::string("\0\0\0", 3), "AAAA"},
        {std::string("\xFF\xFE\xFD\xFC", 4), "//79/A=="},
        {std::string("\x00\x10\x83\x10\x51\x87\x20\x92\x8B", 9), "ABCDEFGHIJKL"},
    };
    for (const EncodeGolden &c : cases) {
        EXPECT_EQ(hikari::legacy::base64(c.input), c.encoded);
        EXPECT_EQ(hikari::api::base64(c.input), c.encoded);
        EXPECT_EQ(hikari::legacy::fromBase64(c.encoded), c.input);
        EXPECT_EQ(hikari::api::fromBase64(c.encoded), c.input);
    }

    std::string allBytes(256, '\0');
    for (int i = 0; i < 256; ++i)
        allBytes[static_cast<std::size_t>(i)] = static_cast<char>(i);
    const std::string encoded = hikari::api::base64(allBytes);
    EXPECT_EQ(encoded, hikari::legacy::base64(allBytes));
    EXPECT_EQ(hikari::api::fromBase64(encoded), allBytes);
}

TEST(Base64Oracle, EdgePaddingAndInvalidInputsMatchLegacy)
{
    const std::vector<std::string> inputs{
        "",         "A",        "AB",       "ABC",      "=",        "==",       "===",      "====",
        "A===",     "AB==",     "ABC=",     "ABCD",     "AA=A",     "A=AA",     "=AAA",     "AA==AAAA",
        "AAA=AAAA", "AAA====",  "ABCD====", "ABCDAB==", "ABCDABC=", "AB\n=",    "AB =",     "AB-_",
        "////",     "++++",     std::string("AB\0=", 4), std::string("\xFF\xFF\xFF\xFF", 4),
    };
    for (const std::string &input : inputs)
        EXPECT_EQ(hikari::api::fromBase64(input), hikari::legacy::fromBase64(input))
            << ::testing::PrintToString(input);
}

TEST(Base64Oracle, RandomPayloadsAndTextMatchSideBySide)
{
    std::mt19937 rng(1704);
    for (std::size_t len = 0; len <= 128; ++len) {
        std::string raw(len, '\0');
        for (char &ch : raw)
            ch = static_cast<char>(rng() & 0xFFu);
        const std::string rustEnc = hikari::api::base64(raw);
        const std::string cppEnc = hikari::legacy::base64(raw);
        ASSERT_EQ(rustEnc, cppEnc) << "len=" << len;
        ASSERT_EQ(hikari::api::fromBase64(rustEnc), raw) << "len=" << len;
    }

    static constexpr std::string_view kAlphabet =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=-_ \n\x00\x7f\xff";
    for (int i = 0; i < 5'000; ++i) {
        const std::size_t len = rng() % 64;
        std::string text(len, '\0');
        for (char &ch : text)
            ch = kAlphabet[rng() % kAlphabet.size()];
        ASSERT_EQ(hikari::api::fromBase64(text), hikari::legacy::fromBase64(text))
            << "case=" << i << " text=" << ::testing::PrintToString(text);
    }
}
