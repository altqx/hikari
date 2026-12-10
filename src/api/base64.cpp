#include "hikari/api/base64.h"

#include "hikari-base64-bridge/src/lib.rs.h"
#include "rust/cxx.h"

#include <cstdint>

namespace hikari::api {

std::string base64(std::string_view bytes)
{
    try {
        const auto encoded = ::hikari::rust::base64::encode(
            ::rust::Slice<const std::uint8_t>(reinterpret_cast<const std::uint8_t *>(bytes.data()), bytes.size()));
        return std::string(encoded.data(), encoded.size());
    } catch (const ::rust::Error &) {
        return {};
    }
}

std::optional<std::string> fromBase64(std::string_view text)
{
    try {
        const auto decoded = ::hikari::rust::base64::decode(
            ::rust::Slice<const std::uint8_t>(reinterpret_cast<const std::uint8_t *>(text.data()), text.size()));
        if (!decoded.ok)
            return std::nullopt;
        return std::string(reinterpret_cast<const char *>(decoded.bytes.data()), decoded.bytes.size());
    } catch (const ::rust::Error &) {
        return std::nullopt;
    }
}

}
