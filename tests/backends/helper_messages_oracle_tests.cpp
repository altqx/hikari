#include "legacy_helper_messages.h"

#include "hikari/backends/helper_protocol.h"

#include <gtest/gtest.h>

#include <bit>
#include <cstdio>
#include <fstream>
#include <random>
#include <sstream>
#include <string>
#include <vector>

namespace helper = hikari::backends::helper;
namespace legacy = hikari::backends::helper::legacy;

namespace {

std::vector<std::byte> fromHex(const std::string &hex)
{
    std::vector<std::byte> out;
    if (hex == "-")
        return out;
    for (std::size_t i = 0; i + 1 < hex.size(); i += 2)
        out.push_back(static_cast<std::byte>(std::stoul(hex.substr(i, 2), nullptr, 16)));
    return out;
}

std::string toHex(const std::byte *data, std::size_t size)
{
    if (size == 0)
        return "-";
    std::string out;
    char digits[3];
    for (std::size_t i = 0; i < size; ++i) {
        std::snprintf(digits, sizeof digits, "%02x", static_cast<unsigned>(data[i]));
        out += digits;
    }
    return out;
}

std::string toHex(const std::vector<std::byte> &bytes)
{
    return toHex(bytes.data(), bytes.size());
}

std::vector<std::string> split(const std::string &text, char by)
{
    std::vector<std::string> out;
    if (text == "-")
        return out;
    std::string part;
    std::istringstream in(text);
    while (std::getline(in, part, by))
        out.push_back(part);
    return out;
}

template <typename Writer> std::vector<std::byte> write(const std::vector<std::string> &fields)
{
    Writer w;
    for (const std::string &field : fields) {
        const auto colon = field.find(':');
        const std::string type = field.substr(0, colon), value = field.substr(colon + 1);
        if (type == "u8")
            w.u8(static_cast<std::uint8_t>(std::stoul(value)));
        else if (type == "i32")
            w.i32(static_cast<std::int32_t>(std::stol(value)));
        else if (type == "i64")
            w.i64(std::stoll(value));
        else if (type == "f64")
            w.f64(std::bit_cast<double>(static_cast<std::uint64_t>(std::stoull(value, nullptr, 16))));
        else if (type == "str") {
            const auto bytes = fromHex(value);
            w.str(std::string(reinterpret_cast<const char *>(bytes.data()), bytes.size()));
        } else
            w.bytes(fromHex(value));
    }
    return w.take();
}

struct Read {
    std::string values;
    bool ok = false;
    bool atEnd = false;
};

template <typename Reader> Read read(const std::vector<std::byte> &payload, const std::vector<std::string> &types)
{
    Reader r(payload);
    std::vector<std::string> values;
    char buf[32];
    for (const std::string &type : types) {
        if (type == "u8")
            values.push_back(std::to_string(r.u8()));
        else if (type == "i32")
            values.push_back(std::to_string(r.i32()));
        else if (type == "i64")
            values.push_back(std::to_string(r.i64()));
        else if (type == "f64") {
            std::snprintf(buf, sizeof buf, "%016llx",
                          static_cast<unsigned long long>(std::bit_cast<std::uint64_t>(r.f64())));
            values.push_back(buf);
        } else if (type == "str") {
            const std::string s = r.str();
            values.push_back(toHex(reinterpret_cast<const std::byte *>(s.data()), s.size()));
        } else if (type == "view") {
            const auto v = r.view();
            values.push_back(toHex(v.data(), v.size()));
        } else
            values.push_back(toHex(r.bytes()));
    }
    std::string joined;
    for (const std::string &v : values)
        joined += (joined.empty() ? "" : ",") + v;
    return {joined.empty() ? "-" : joined, r.ok(), r.atEnd()};
}

}

TEST(HelperMessagesOracle, BothWritersAndReadersGiveEveryGolden)
{
    std::ifstream file(HIKARI_MESSAGES_GOLDENS);
    ASSERT_TRUE(file);
    std::string line;
    int writes = 0, reads = 0, failedReads = 0;
    while (std::getline(file, line)) {
        if (line.empty() || line.front() == '#')
            continue;
        std::istringstream in(line);
        std::string kind;
        in >> kind;
        if (kind == "w") {
            std::string fields, payload;
            in >> fields >> payload;
            EXPECT_EQ(toHex(write<helper::Writer>(split(fields, ','))), payload) << line;
            EXPECT_EQ(toHex(write<legacy::Writer>(split(fields, ','))), payload) << line;
            ++writes;
        } else {
            std::string payload, types, values;
            int ok = 0, atEnd = 0;
            in >> payload >> types >> values >> ok >> atEnd;
            const auto bytes = fromHex(payload);
            for (const Read &got : {read<helper::Reader>(bytes, split(types, ',')), read<legacy::Reader>(bytes, split(types, ','))}) {
                EXPECT_EQ(got.values, values) << line;
                EXPECT_EQ(got.ok, ok == 1) << line;
                EXPECT_EQ(got.atEnd, atEnd == 1) << line;
            }
            ++reads;
            failedReads += ok == 0;
        }
    }
    EXPECT_GE(writes, 300);
    EXPECT_GE(reads, 300);
    EXPECT_GE(failedReads, 80);
}

TEST(HelperMessagesOracle, SeededPayloadsReadAlikeIncludingViews)
{
    std::mt19937_64 rng(1682);
    const char *types[] = {"u8", "i32", "i64", "f64", "str", "bytes", "view"};
    for (int c = 0; c < 2000; ++c) {
        std::vector<std::byte> payload(rng() % 64);
        for (auto &b : payload)
            b = static_cast<std::byte>(rng() % 4 == 0 ? rng() % 8 : rng());
        std::vector<std::string> script(rng() % 12);
        for (auto &t : script)
            t = types[rng() % 7];
        const Read rust = read<helper::Reader>(payload, script);
        const Read cpp = read<legacy::Reader>(payload, script);
        ASSERT_EQ(rust.values, cpp.values) << toHex(payload);
        ASSERT_EQ(rust.ok, cpp.ok) << toHex(payload);
        ASSERT_EQ(rust.atEnd, cpp.atEnd) << toHex(payload);
    }
}

TEST(HelperMessagesOracle, AViewPointsIntoThePayload)
{
    const auto payload = helper::Writer().i32(1).bytes(std::vector<std::byte>(16, std::byte{7})).take();
    helper::Reader r(payload);
    EXPECT_EQ(r.i32(), 1);
    const auto view = r.view();
    EXPECT_EQ(view.data(), payload.data() + 8);
    EXPECT_EQ(view.size(), 16u);
    EXPECT_TRUE(r.ok() && r.atEnd());
}
