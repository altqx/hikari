#include "hikari/application/keyframe_files.h"

#include "hikari-keyframes-bridge/src/lib.rs.h"
#include "rust/cxx.h"

#include <string>

namespace hikari::application {

std::vector<int> parseKeyframes(std::string_view text)
{
    try {
        const auto frames = ::hikari::rust::keyframes::parse_keyframes(
            ::rust::Slice<const std::uint8_t>(reinterpret_cast<const std::uint8_t *>(text.data()), text.size()));
        return std::vector<int>(frames.begin(), frames.end());
    } catch (const ::rust::Error &) {
        return {};
    }
}

std::string formatKeyframes(const std::vector<std::int64_t> &frames)
{
    std::string out = "# keyframe format v1\nfps 0\n";
    for (const std::int64_t frame : frames)
        out += std::to_string(frame) + '\n';
    return out;
}

}
