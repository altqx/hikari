#include "hikari/api/base64.h"

#include "hikari-base64-bridge/src/lib.rs.h"
#include "rust/cxx.h"

#include <cstdint>

namespace hikari::api {

std::string base64(std::string_view bytes)
{
    if (bytes.empty())
        return {};
    const std::size_t outLen = (bytes.size() + 2) / 3 * 4;
    std::string out;
    out.resize_and_overwrite(outLen, [&](char *buf, std::size_t cap) noexcept -> std::size_t {
        try {
            return ::hikari::rust::base64::encode_into(
                ::rust::Slice<const std::uint8_t>(reinterpret_cast<const std::uint8_t *>(bytes.data()), bytes.size()),
                ::rust::Slice<std::uint8_t>(reinterpret_cast<std::uint8_t *>(buf), cap));
        } catch (const ::rust::Error &) {
            return 0;
        }
    });
    return out;
}

std::optional<std::string> fromBase64(std::string_view text)
{
    if (text.size() % 4 != 0)
        return std::nullopt;
    if (text.empty())
        return std::string();
    const std::size_t maxLen = text.size() / 4 * 3;
    std::string out;
    bool ok = false;
    out.resize_and_overwrite(maxLen, [&](char *buf, std::size_t cap) noexcept -> std::size_t {
        try {
            const std::int64_t written = ::hikari::rust::base64::decode_into(
                ::rust::Slice<const std::uint8_t>(reinterpret_cast<const std::uint8_t *>(text.data()), text.size()),
                ::rust::Slice<std::uint8_t>(reinterpret_cast<std::uint8_t *>(buf), cap));
            if (written < 0)
                return 0;
            ok = true;
            return static_cast<std::size_t>(written);
        } catch (const ::rust::Error &) {
            return 0;
        }
    });
    if (!ok)
        return std::nullopt;
    return out;
}

}
