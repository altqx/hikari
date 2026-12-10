#pragma once

#include <atomic>
#include <cstdint>

namespace hikari::core::counters {

extern std::atomic<std::uint64_t> documentLinesCalls;

}
