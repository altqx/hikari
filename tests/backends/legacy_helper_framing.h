#pragma once

// The C++ codec from before the Rust port, kept as its oracle until a beta passes with zero differences (#1682).

#include "hikari/backends/helper_protocol.h"

namespace hikari::backends::helper::legacy {

std::vector<std::byte> encode(const Frame &frame);

class Decoder {
public:
    void feed(const std::byte *data, std::size_t size);
    std::optional<Frame> next();
    bool failed() const { return m_failed; }

private:
    std::vector<std::byte> m_buffer;
    std::size_t m_offset = 0;
    bool m_failed = false;
};

}
