#pragma once

// The C++ reader and writer from before the Rust port, kept as their oracle until a beta passes with zero differences (#1690).

#include "hikari/application/motion_data.h"

#include <optional>
#include <string>
#include <string_view>

namespace hikari::legacy {

std::optional<application::MotionTrack> parseMotionData(std::u8string_view text);
std::u8string writeMotionData(const application::MotionTrack &track);

}
