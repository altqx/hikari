#pragma once

#include <functional>

namespace hikari::ui::freed_memory {

/// glibc: at most `max` malloc arenas from now on (mallopt M_ARENA_MAX). Elsewhere: nothing.
void capArenas(int max);
/// glibc: how many malloc arenas exist (malloc_info's heaps). Elsewhere: 0.
int arenas();
/// Logs arenas() under hikari.memory (debug).
void logArenas();
/// Gives freed memory back to the OS once, 2 s after the last call, on a QThreadPool::globalInstance() thread.
void returnSoon();
/// What returnSoon() runs on that thread; glibc malloc_trim(0) by default. Empty restores the default.
void setReturn(std::function<void()> giveBack);

}
