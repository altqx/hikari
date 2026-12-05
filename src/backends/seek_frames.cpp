#include "hikari/backends/seek_frames.h"

#include <cstdlib>

namespace hikari::backends {

bool answersSeek(SeekFrame frame, std::int64_t requestedUs, std::optional<std::int64_t>)
{
    return std::abs(frame.startUs - requestedUs) <= frame.durationUs + 1000;
}

}
