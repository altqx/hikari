#include "hikari/backends/helper_protocol.h"

#include "hikari-helper-framing-bridge/src/lib.rs.h"
#include "hikari-helper-messages-bridge/src/lib.rs.h"
#include "rust/cxx.h"

#include <array>
#include <cstdio>
#include <cstdlib>
#include <cstring>

namespace hikari::backends::helper {

namespace {

namespace bridge = ::hikari::rust::framing;
namespace messages = ::hikari::rust::messages;

bridge::FrameHeader headerOf(const Frame &f)
{
    return {static_cast<std::uint16_t>(f.kind), f.code, f.session, f.run, f.request};
}

::rust::Slice<const std::uint8_t> rustBytes(const void *data, std::size_t size)
{
    return {static_cast<const std::uint8_t *>(data), size};
}

template <typename Put> void putField(std::vector<std::byte> &out, std::size_t size, Put put)
{
    const std::size_t at = out.size();
    out.resize(at + size);
    if (!put(::rust::Slice<std::uint8_t>(reinterpret_cast<std::uint8_t *>(out.data() + at), size))) {
        std::fputs("hikari: a payload field did not fit the size the Rust bridge gave for it\n", stderr);
        std::abort();
    }
}

::rust::Slice<const std::uint8_t> payloadOf(const std::vector<std::byte> &payload)
{
    return rustBytes(payload.data(), payload.size());
}

}

std::optional<std::array<std::byte, kHeaderSize>> encodeHeader(const Frame &f)
{
    std::array<std::byte, kHeaderSize> header{};
    const ::rust::Slice<std::uint8_t> out{reinterpret_cast<std::uint8_t *>(header.data()), header.size()};
    if (!bridge::encode_header(headerOf(f), f.payload.size(), out))
        return std::nullopt;
    return header;
}

std::optional<std::vector<std::byte>> encode(const Frame &f)
{
    const auto header = encodeHeader(f);
    if (!header)
        return std::nullopt;
    std::vector<std::byte> out;
    out.reserve(kHeaderSize + f.payload.size());
    out.insert(out.end(), header->begin(), header->end());
    out.insert(out.end(), f.payload.begin(), f.payload.end());
    return out;
}

struct Decoder::State {
    ::rust::Box<bridge::FrameDecoder> rust = bridge::new_frame_decoder();
    bool panicked = false;
};

Decoder::Decoder() : m_state(std::make_unique<State>()) {}
Decoder::~Decoder() = default;

void Decoder::feed(const std::byte *data, std::size_t size)
{
    try {
        m_state->rust->feed({reinterpret_cast<const std::uint8_t *>(data), size});
    } catch (const ::rust::Error &) {
        m_state->panicked = true;
    }
}

std::optional<Frame> Decoder::next()
{
    if (m_state->panicked)
        return std::nullopt;
    bridge::FrameHeader h{};
    try {
        if (!m_state->rust->take_frame(h))
            return std::nullopt;
    } catch (const ::rust::Error &) {
        m_state->panicked = true;
        return std::nullopt;
    }
    const auto payload = m_state->rust->payload();
    const auto *p = reinterpret_cast<const std::byte *>(payload.data());
    return Frame{static_cast<Kind>(h.kind), h.code, h.session, h.run, h.request, {p, p + payload.size()}};
}

bool Decoder::failed() const
{
    return m_state->panicked || m_state->rust->failed();
}

Writer &Writer::u8(std::uint8_t v)
{
    putField(m_out, messages::u8_len(), [v](auto slot) { return messages::put_u8(slot, v); });
    return *this;
}
Writer &Writer::i32(std::int32_t v)
{
    putField(m_out, messages::i32_len(), [v](auto slot) { return messages::put_i32(slot, v); });
    return *this;
}
Writer &Writer::i64(std::int64_t v)
{
    putField(m_out, messages::i64_len(), [v](auto slot) { return messages::put_i64(slot, v); });
    return *this;
}
Writer &Writer::f64(double v)
{
    putField(m_out, messages::f64_len(), [v](auto slot) { return messages::put_f64(slot, v); });
    return *this;
}
Writer &Writer::raw(const void *data, std::size_t size)
{
    putField(m_out, messages::bytes_len(size),
             [field = rustBytes(data, size)](auto slot) { return messages::put_bytes(slot, field); });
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

std::uint8_t Reader::u8()
{
    return messages::read_u8(payloadOf(m_in), m_pos, m_ok);
}
std::int32_t Reader::i32()
{
    return messages::read_i32(payloadOf(m_in), m_pos, m_ok);
}
std::int64_t Reader::i64()
{
    return messages::read_i64(payloadOf(m_in), m_pos, m_ok);
}
double Reader::f64()
{
    return messages::read_f64(payloadOf(m_in), m_pos, m_ok);
}
std::span<const std::byte> Reader::view()
{
    std::size_t length = 0;
    const std::size_t offset = messages::read_view(payloadOf(m_in), m_pos, m_ok, length);
    return {m_in.data() + offset, length};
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

std::vector<std::byte> bytesOf(const std::string &text)
{
    std::vector<std::byte> out(text.size());
    std::memcpy(out.data(), text.data(), text.size());
    return out;
}

std::string textOf(const std::vector<std::byte> &bytes)
{
    return std::string(reinterpret_cast<const char *>(bytes.data()), bytes.size());
}

}
