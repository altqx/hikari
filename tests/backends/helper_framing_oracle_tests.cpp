#include "legacy_helper_framing.h"

#include "hikari/backends/helper_protocol.h"

#include <gtest/gtest.h>

#include <algorithm>
#include <fstream>
#include <random>
#include <sstream>
#include <string>
#include <vector>

using namespace hikari::backends::helper;

namespace {

struct Golden {
    Frame frame;
    std::vector<std::byte> bytes;
};

std::vector<std::byte> fromHex(const std::string &hex)
{
    std::vector<std::byte> out;
    for (std::size_t i = 0; i + 1 < hex.size(); i += 2)
        out.push_back(static_cast<std::byte>(std::stoul(hex.substr(i, 2), nullptr, 16)));
    return out;
}

// One frame per line: kind code session run request payload-hex frame-hex ("-" for an empty payload).
std::vector<Golden> goldens()
{
    std::ifstream file(HIKARI_FRAMING_GOLDENS);
    std::vector<Golden> out;
    std::string line;
    while (std::getline(file, line)) {
        if (line.empty() || line.front() == '#')
            continue;
        std::istringstream fields(line);
        unsigned kind = 0, code = 0;
        std::uint64_t session = 0, run = 0, request = 0;
        std::string payload, bytes;
        fields >> kind >> code >> session >> run >> request >> payload >> bytes;
        out.push_back({Frame{static_cast<Kind>(kind), static_cast<std::uint16_t>(code), session, run, request,
                             payload == "-" ? std::vector<std::byte>{} : fromHex(payload)},
                       fromHex(bytes)});
    }
    return out;
}

void expectSame(const Frame &a, const Frame &b)
{
    EXPECT_EQ(a.kind, b.kind);
    EXPECT_EQ(a.code, b.code);
    EXPECT_EQ(a.session, b.session);
    EXPECT_EQ(a.run, b.run);
    EXPECT_EQ(a.request, b.request);
    EXPECT_EQ(a.payload, b.payload);
}

template <typename D> std::vector<Frame> drain(D &decoder)
{
    std::vector<Frame> out;
    while (auto frame = decoder.next())
        out.push_back(std::move(*frame));
    return out;
}

}

TEST(HelperFramingOracle, BothEncodersWriteTheGoldenBytes)
{
    const auto all = goldens();
    ASSERT_GE(all.size(), 6u);
    for (const auto &g : all) {
        EXPECT_EQ(legacy::encode(g.frame), g.bytes);
        EXPECT_EQ(encode(g.frame), g.bytes);
    }
}

TEST(HelperFramingOracle, BothDecodersReadTheGoldenBytes)
{
    for (const auto &g : goldens()) {
        legacy::Decoder before;
        Decoder now;
        before.feed(g.bytes.data(), g.bytes.size());
        now.feed(g.bytes.data(), g.bytes.size());
        const auto a = drain(before);
        const auto b = drain(now);
        ASSERT_EQ(a.size(), 1u);
        ASSERT_EQ(b.size(), 1u);
        expectSame(a.front(), g.frame);
        expectSame(b.front(), g.frame);
    }
}

TEST(HelperFramingOracle, RandomStreamsInRandomReadsDecodeAlike)
{
    std::mt19937_64 random(1682);
    auto below = [&](std::uint64_t n) { return std::uniform_int_distribution<std::uint64_t>(0, n - 1)(random); };
    for (int stream = 0; stream < 300; ++stream) {
        std::vector<std::byte> bytes;
        const auto frames = 1 + below(40);
        for (std::uint64_t i = 0; i < frames; ++i) {
            Frame f{static_cast<Kind>(below(1 << 16)), static_cast<std::uint16_t>(below(1 << 16)), random(),
                    random(), random(), {}};
            f.payload.resize(below(20) == 0 ? below(200'000) : below(600));
            for (auto &b : f.payload)
                b = static_cast<std::byte>(below(256));
            const auto encoded = legacy::encode(f);
            const auto at = bytes.size();
            bytes.insert(bytes.end(), encoded.begin(), encoded.end());
            if (below(30) == 0)
                bytes[at + below(4)] = std::byte{'x'};
            else if (below(30) == 0)
                bytes[at + 7] = std::byte{0x10};
        }
        legacy::Decoder before;
        Decoder now;
        std::size_t done = 0;
        while (done < bytes.size()) {
            const auto size = std::min<std::size_t>(bytes.size() - done, 1 + below(below(8) == 0 ? 70'000 : 64));
            before.feed(bytes.data() + done, size);
            now.feed(bytes.data() + done, size);
            done += size;
            const auto a = drain(before);
            const auto b = drain(now);
            ASSERT_EQ(a.size(), b.size()) << "stream " << stream << " at byte " << done;
            for (std::size_t i = 0; i < a.size(); ++i)
                expectSame(a[i], b[i]);
            ASSERT_EQ(before.failed(), now.failed()) << "stream " << stream << " at byte " << done;
        }
    }
}
