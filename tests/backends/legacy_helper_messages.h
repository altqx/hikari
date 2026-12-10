#pragma once

// The C++ payload fields from before the Rust port, kept as their oracle until a beta passes with zero differences (#1682).

#include <cstddef>
#include <cstdint>
#include <span>
#include <string>
#include <vector>

namespace hikari::backends::helper::legacy {

class Writer {
public:
    Writer &u8(std::uint8_t v);
    Writer &i32(std::int32_t v);
    Writer &i64(std::int64_t v);
    Writer &f64(double v);
    Writer &str(const std::string &v);
    Writer &bytes(const std::vector<std::byte> &v);
    Writer &raw(const void *data, std::size_t size);
    std::vector<std::byte> take() { return std::move(m_out); }

private:
    std::vector<std::byte> m_out;
};

class Reader {
public:
    explicit Reader(const std::vector<std::byte> &payload) : m_in(payload) {}
    std::uint8_t u8();
    std::int32_t i32();
    std::int64_t i64();
    double f64();
    std::string str();
    std::vector<std::byte> bytes();
    std::span<const std::byte> view();
    bool ok() const { return m_ok; }
    bool atEnd() const { return m_pos == m_in.size(); }

private:
    bool need(std::size_t n);
    const std::vector<std::byte> &m_in;
    std::size_t m_pos = 0;
    bool m_ok = true;
};

}
