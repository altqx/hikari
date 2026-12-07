#pragma once

#include <cstdint>
#include <optional>

namespace hikari::backends {

struct SeekFrame {
    std::int64_t startUs = 0;
    std::int64_t durationUs = 0;
};

// Whether a frame the player hands over after a seek to requestedUs shows the seek's result, not
// one decoded before it. previousUs is the last frame seen before the seek, if any.
bool answersSeek(SeekFrame frame, std::int64_t requestedUs, std::optional<std::int64_t> previousUs);

}
