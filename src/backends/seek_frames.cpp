#include "hikari/backends/seek_frames.h"

namespace hikari::backends {

bool answersSeek(SeekFrame frame, std::int64_t requestedUs, std::optional<std::int64_t> previousUs)
{
    const std::int64_t slack = frame.durationUs + 1000;
    if (frame.startUs < requestedUs - slack)
        return false;
    if (frame.startUs <= requestedUs + slack)
        return true;
    return !previousUs || requestedUs >= *previousUs || frame.startUs < *previousUs;
}

}
