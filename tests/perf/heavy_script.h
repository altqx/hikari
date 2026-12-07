#pragma once

#include <cstddef>
#include <memory>
#include <vector>

namespace hikari::perf {

// 1080p signs with moves, blurs, rotations, clips and drawings, from 0:00 to 1:00, in Titillium Web.
std::vector<std::byte> heavyScript();
std::shared_ptr<const std::vector<std::byte>> testFont();

}
