#pragma once

// The C++ parser from before the Rust port, kept as its oracle until a beta passes with zero differences (#1682).

#include <string_view>
#include <vector>

namespace hikari::legacy {

std::vector<int> parseKeyframes(std::string_view text);

}
