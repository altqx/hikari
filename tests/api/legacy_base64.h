#pragma once

// The C++ codec from before the Rust port, kept as its oracle until a beta passes with zero differences (#1704).

#include <optional>
#include <string>
#include <string_view>

namespace hikari::legacy {

std::string base64(std::string_view bytes);
std::optional<std::string> fromBase64(std::string_view text);

}
