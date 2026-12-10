#include "legacy_helper_messages.h"

#include <bit>

namespace hikari::backends::helper::legacy {

namespace {

template <typename T> void put(std::vector<std::byte> &out, T value)
{
    for (std::size_t i = 0; i < sizeof(T); ++i)
        out.push_back(static_cast<std::byte>((static_cast<std::uint64_t>(value) >> (8 * i)) & 0xff));
}

template <typename T> T get(const std::byte *p)
{
    std::uint64_t v = 0;
    for (std::size_t i = 0; i < sizeof(T); ++i)
        v |= static_cast<std::uint64_t>(p[i]) << (8 * i);
    return static_cast<T>(v);
}

}

Writer &Writer::u8(std::uint8_t v)
{
    put<std::uint8_t>(m_out, v);
    return *this;
}
Writer &Writer::i32(std::int32_t v)
{
    put<std::uint32_t>(m_out, static_cast<std::uint32_t>(v));
    return *this;
}
Writer &Writer::i64(std::int64_t v)
{
    put<std::uint64_t>(m_out, static_cast<std::uint64_t>(v));
    return *this;
}
Writer &Writer::f64(double v)
{
    return i64(std::bit_cast<std::int64_t>(v));
}
Writer &Writer::raw(const void *data, std::size_t size)
{
    put<std::uint32_t>(m_out, static_cast<std::uint32_t>(size));
    const auto *b = static_cast<const std::byte *>(data);
    m_out.insert(m_out.end(), b, b + size);
    return *this;
}
Writer &Writer::str(const std::string &v)
{
    return raw(v.data(), v.size());
}
Writer &Writer::bytes(const std::vector<std::byte> &v)
{
    return raw(v.data(), v.size());
}

bool Reader::need(std::size_t n)
{
    if (!m_ok || m_in.size() - m_pos < n) {
        m_ok = false;
        return false;
    }
    return true;
}
std::uint8_t Reader::u8()
{
    if (!need(1))
        return 0;
    return get<std::uint8_t>(m_in.data() + m_pos++);
}
std::int32_t Reader::i32()
{
    if (!need(4))
        return 0;
    const auto v = static_cast<std::int32_t>(get<std::uint32_t>(m_in.data() + m_pos));
    m_pos += 4;
    return v;
}
std::int64_t Reader::i64()
{
    if (!need(8))
        return 0;
    const auto v = static_cast<std::int64_t>(get<std::uint64_t>(m_in.data() + m_pos));
    m_pos += 8;
    return v;
}
double Reader::f64()
{
    return std::bit_cast<double>(i64());
}
std::span<const std::byte> Reader::view()
{
    const auto n = static_cast<std::uint32_t>(i32());
    if (!need(n))
        return {};
    const std::span<const std::byte> out(m_in.data() + m_pos, n);
    m_pos += n;
    return out;
}
std::vector<std::byte> Reader::bytes()
{
    const auto v = view();
    return {v.begin(), v.end()};
}
std::string Reader::str()
{
    const auto v = view();
    return std::string(reinterpret_cast<const char *>(v.data()), v.size());
}

}
