#if defined(__GLIBC__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include "heap_counter.h"

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <limits>

#if defined(__SANITIZE_ADDRESS__) || defined(__SANITIZE_THREAD__)
#define HIKARI_PERF_ALLOC_SANITIZER 1
#elif defined(__has_feature)
#if __has_feature(address_sanitizer) || __has_feature(thread_sanitizer) || __has_feature(memory_sanitizer)
#define HIKARI_PERF_ALLOC_SANITIZER 1
#endif
#endif

#if !defined(HIKARI_PERF_ALLOC_SANITIZER) && defined(__GLIBC__)
#define HIKARI_PERF_COUNTER_GLIBC 1
#include <cerrno>
#include <cstring>
#include <dlfcn.h>
#include <malloc.h>
#elif !defined(HIKARI_PERF_ALLOC_SANITIZER) && defined(_WIN32)
#define HIKARI_PERF_COUNTER_WINDOWS 1
#include <malloc.h>
#include <new>
#endif

namespace {

std::atomic<bool> g_counting{false};
std::atomic<std::int64_t> g_live{0};
std::atomic<std::int64_t> g_peak{0};

#if defined(HIKARI_PERF_COUNTER_GLIBC) || defined(HIKARI_PERF_COUNTER_WINDOWS)

void raisePeak(std::int64_t now) noexcept
{
    auto peak = g_peak.load(std::memory_order_relaxed);
    while (now > peak && !g_peak.compare_exchange_weak(peak, now, std::memory_order_relaxed)) {
    }
}

void recordAlloc(std::size_t bytes) noexcept
{
    if (!g_counting.load(std::memory_order_relaxed) || bytes == 0)
        return;
    const auto delta = static_cast<std::int64_t>(bytes);
    const auto now = g_live.fetch_add(delta, std::memory_order_relaxed) + delta;
    raisePeak(now);
}

void recordFree(std::size_t bytes) noexcept
{
    if (!g_counting.load(std::memory_order_relaxed) || bytes == 0)
        return;
    g_live.fetch_sub(static_cast<std::int64_t>(bytes), std::memory_order_relaxed);
}

#endif

#if defined(HIKARI_PERF_COUNTER_GLIBC)

void recordRealloc(std::size_t oldBytes, std::size_t newBytes) noexcept
{
    if (!g_counting.load(std::memory_order_relaxed))
        return;
    const auto delta = static_cast<std::int64_t>(newBytes) - static_cast<std::int64_t>(oldBytes);
    if (delta == 0)
        return;
    const auto now = g_live.fetch_add(delta, std::memory_order_relaxed) + delta;
    if (delta > 0)
        raisePeak(now);
}

// Serves allocations made by dlsym(RTLD_NEXT, ...) while resolving the real allocator symbols.
constexpr std::size_t kBootstrapBytes = 65536;
alignas(std::max_align_t) unsigned char g_bootstrap[kBootstrapBytes];
std::atomic<std::size_t> g_bootstrapOffset{0};

struct BootstrapChunk {
    std::atomic<const void *> ptr{nullptr};
    std::atomic<std::size_t> size{0};
};

constexpr std::size_t kBootstrapChunks = 64;
BootstrapChunk g_bootstrapChunks[kBootstrapChunks];
std::atomic<std::size_t> g_bootstrapCount{0};

bool isBootstrap(const void *ptr) noexcept
{
    const auto addr = reinterpret_cast<std::uintptr_t>(ptr);
    const auto base = reinterpret_cast<std::uintptr_t>(g_bootstrap);
    return addr >= base && addr < base + kBootstrapBytes;
}

std::size_t bootstrapUsableSize(const void *ptr) noexcept
{
    const std::size_t count = g_bootstrapCount.load(std::memory_order_acquire);
    const std::size_t limit = count < kBootstrapChunks ? count : kBootstrapChunks;
    for (std::size_t i = 0; i < limit; ++i) {
        if (g_bootstrapChunks[i].ptr.load(std::memory_order_acquire) == ptr)
            return g_bootstrapChunks[i].size.load(std::memory_order_relaxed);
    }
    return 0;
}

void *bootstrapAlloc(std::size_t size, std::size_t align = alignof(std::max_align_t)) noexcept
{
    if (size == 0)
        size = 1;
    if (align < alignof(std::max_align_t))
        align = alignof(std::max_align_t);
    std::size_t cur = g_bootstrapOffset.load(std::memory_order_relaxed);
    for (;;) {
        const std::size_t aligned = (cur + align - 1) & ~(align - 1);
        if (aligned + size > kBootstrapBytes)
            return nullptr;
        if (g_bootstrapOffset.compare_exchange_weak(cur, aligned + size, std::memory_order_relaxed)) {
            void *ptr = g_bootstrap + aligned;
            const std::size_t slot = g_bootstrapCount.fetch_add(1, std::memory_order_relaxed);
            if (slot < kBootstrapChunks) {
                g_bootstrapChunks[slot].size.store(size, std::memory_order_relaxed);
                g_bootstrapChunks[slot].ptr.store(ptr, std::memory_order_release);
            }
            return ptr;
        }
    }
}

struct RealAlloc {
    void *(*malloc)(std::size_t) = nullptr;
    void *(*calloc)(std::size_t, std::size_t) = nullptr;
    void *(*realloc)(void *, std::size_t) = nullptr;
    void (*free)(void *) = nullptr;
    std::size_t (*malloc_usable_size)(void *) = nullptr;
    int (*posix_memalign)(void **, std::size_t, std::size_t) = nullptr;
    void *(*aligned_alloc)(std::size_t, std::size_t) = nullptr;
    void *(*memalign)(std::size_t, std::size_t) = nullptr;
    void *(*valloc)(std::size_t) = nullptr;
    void *(*pvalloc)(std::size_t) = nullptr;
};

RealAlloc g_real;
std::atomic<int> g_initState{0};
thread_local bool t_inInit = false;
thread_local int t_inHook = 0;

struct HookGuard {
    HookGuard() noexcept { ++t_inHook; }
    ~HookGuard() noexcept { --t_inHook; }
};

bool ensureInit() noexcept
{
    if (g_initState.load(std::memory_order_acquire) == 2)
        return true;
    if (t_inInit)
        return false;
    int expected = 0;
    if (g_initState.compare_exchange_strong(expected, 1, std::memory_order_acq_rel)) {
        t_inInit = true;
        g_real.malloc = reinterpret_cast<decltype(g_real.malloc)>(dlsym(RTLD_NEXT, "malloc"));
        g_real.calloc = reinterpret_cast<decltype(g_real.calloc)>(dlsym(RTLD_NEXT, "calloc"));
        g_real.realloc = reinterpret_cast<decltype(g_real.realloc)>(dlsym(RTLD_NEXT, "realloc"));
        g_real.free = reinterpret_cast<decltype(g_real.free)>(dlsym(RTLD_NEXT, "free"));
        g_real.malloc_usable_size =
            reinterpret_cast<decltype(g_real.malloc_usable_size)>(dlsym(RTLD_NEXT, "malloc_usable_size"));
        g_real.posix_memalign = reinterpret_cast<decltype(g_real.posix_memalign)>(dlsym(RTLD_NEXT, "posix_memalign"));
        g_real.aligned_alloc = reinterpret_cast<decltype(g_real.aligned_alloc)>(dlsym(RTLD_NEXT, "aligned_alloc"));
        g_real.memalign = reinterpret_cast<decltype(g_real.memalign)>(dlsym(RTLD_NEXT, "memalign"));
        g_real.valloc = reinterpret_cast<decltype(g_real.valloc)>(dlsym(RTLD_NEXT, "valloc"));
        g_real.pvalloc = reinterpret_cast<decltype(g_real.pvalloc)>(dlsym(RTLD_NEXT, "pvalloc"));
        t_inInit = false;
        g_initState.store(2, std::memory_order_release);
        return true;
    }
    while (g_initState.load(std::memory_order_acquire) != 2) {
    }
    return true;
}

std::size_t usableSize(void *ptr) noexcept
{
    if (!ptr || isBootstrap(ptr) || !g_real.malloc_usable_size)
        return 0;
    HookGuard guard;
    return g_real.malloc_usable_size(ptr);
}

#elif defined(HIKARI_PERF_COUNTER_WINDOWS)

void *allocUnaligned(std::size_t size) noexcept
{
    void *ptr = std::malloc(size ? size : 1);
    if (ptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(_msize(ptr));
    return ptr;
}

void freeUnaligned(void *ptr) noexcept
{
    if (!ptr)
        return;
    const std::size_t oldBytes = g_counting.load(std::memory_order_relaxed) ? _msize(ptr) : 0;
    std::free(ptr);
    recordFree(oldBytes);
}

void *allocAligned(std::size_t size, std::align_val_t alignment) noexcept
{
    const std::size_t align = static_cast<std::size_t>(alignment);
    void *ptr = _aligned_malloc(size ? size : 1, align);
    if (ptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(_aligned_msize(ptr, align, 0));
    return ptr;
}

void freeAligned(void *ptr, std::align_val_t alignment) noexcept
{
    if (!ptr)
        return;
    const std::size_t align = static_cast<std::size_t>(alignment);
    const std::size_t oldBytes = g_counting.load(std::memory_order_relaxed) ? _aligned_msize(ptr, align, 0) : 0;
    _aligned_free(ptr);
    recordFree(oldBytes);
}

void *allocThrowing(std::size_t size)
{
    for (;;) {
        if (void *ptr = allocUnaligned(size))
            return ptr;
        if (auto handler = std::get_new_handler())
            handler();
        else
            throw std::bad_alloc();
    }
}

void *allocAlignedThrowing(std::size_t size, std::align_val_t alignment)
{
    for (;;) {
        if (void *ptr = allocAligned(size, alignment))
            return ptr;
        if (auto handler = std::get_new_handler())
            handler();
        else
            throw std::bad_alloc();
    }
}

#endif

}

#if defined(HIKARI_PERF_COUNTER_GLIBC)

// Interpose glibc's C allocator so C++, Rust (std::alloc::System), and C library allocations are counted while
// forwarding through RTLD_NEXT to libheaptrack_preload.so when running under heaptrack (#1822).
extern "C" {

__attribute__((visibility("default"))) std::size_t malloc_usable_size(void *ptr) noexcept
{
    if (!ptr)
        return 0;
    if (isBootstrap(ptr))
        return bootstrapUsableSize(ptr);
    if (!ensureInit() || !g_real.malloc_usable_size)
        return 0;
    HookGuard guard;
    return g_real.malloc_usable_size(ptr);
}

__attribute__((visibility("default"))) void *malloc(std::size_t size) noexcept
{
    if (!ensureInit())
        return bootstrapAlloc(size);
    if (t_inHook > 0)
        return g_real.malloc(size);
    void *ptr;
    {
        HookGuard guard;
        ptr = g_real.malloc(size);
    }
    if (ptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(usableSize(ptr));
    return ptr;
}

__attribute__((visibility("default"))) void *calloc(std::size_t nmemb, std::size_t size) noexcept
{
    if (!ensureInit()) {
        if (nmemb != 0 && size > kBootstrapBytes / nmemb)
            return nullptr;
        return bootstrapAlloc(nmemb * size);
    }
    if (t_inHook > 0)
        return g_real.calloc(nmemb, size);
    void *ptr;
    {
        HookGuard guard;
        ptr = g_real.calloc(nmemb, size);
    }
    if (ptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(usableSize(ptr));
    return ptr;
}

__attribute__((visibility("default"))) void *realloc(void *ptr, std::size_t size) noexcept
{
    if (!ptr)
        return malloc(size);
    if (isBootstrap(ptr)) {
        void *out = malloc(size);
        if (out && size > 0) {
            const std::size_t known = bootstrapUsableSize(ptr);
            const auto offset = static_cast<std::size_t>(static_cast<const unsigned char *>(ptr) - g_bootstrap);
            const std::size_t avail = offset < kBootstrapBytes ? kBootstrapBytes - offset : 0;
            const std::size_t copy = known > 0 && known < avail ? known : avail;
            std::memcpy(out, ptr, size < copy ? size : copy);
        }
        return out;
    }
    if (!ensureInit())
        return nullptr;
    if (t_inHook > 0)
        return g_real.realloc(ptr, size);
    const bool count = g_counting.load(std::memory_order_relaxed);
    const std::size_t oldBytes = count ? usableSize(ptr) : 0;
    void *out;
    {
        HookGuard guard;
        out = g_real.realloc(ptr, size);
    }
    if (count) {
        if (out)
            recordRealloc(oldBytes, usableSize(out));
        else if (size == 0)
            recordFree(oldBytes);
    }
    return out;
}

__attribute__((visibility("default"))) void *reallocarray(void *ptr, std::size_t nmemb, std::size_t size) noexcept
{
    if (nmemb != 0 && size > std::numeric_limits<std::size_t>::max() / nmemb) {
        errno = ENOMEM;
        return nullptr;
    }
    return realloc(ptr, nmemb * size);
}

__attribute__((visibility("default"))) void free(void *ptr) noexcept
{
    if (!ptr || isBootstrap(ptr))
        return;
    if (!ensureInit())
        return;
    if (t_inHook > 0) {
        g_real.free(ptr);
        return;
    }
    const std::size_t oldBytes = g_counting.load(std::memory_order_relaxed) ? usableSize(ptr) : 0;
    {
        HookGuard guard;
        g_real.free(ptr);
    }
    recordFree(oldBytes);
}

__attribute__((visibility("default"))) void free_sized(void *ptr, std::size_t) noexcept
{
    free(ptr);
}

__attribute__((visibility("default"))) void free_aligned_sized(void *ptr, std::size_t, std::size_t) noexcept
{
    free(ptr);
}

__attribute__((visibility("default"))) void cfree(void *ptr) noexcept
{
    free(ptr);
}

__attribute__((visibility("default"))) int posix_memalign(void **memptr, std::size_t alignment,
                                                          std::size_t size) noexcept
{
    if (!ensureInit()) {
        void *p = bootstrapAlloc(size, alignment);
        if (!p)
            return ENOMEM;
        *memptr = p;
        return 0;
    }
    if (t_inHook > 0)
        return g_real.posix_memalign(memptr, alignment, size);
    int rc;
    {
        HookGuard guard;
        rc = g_real.posix_memalign(memptr, alignment, size);
    }
    if (rc == 0 && memptr && *memptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(usableSize(*memptr));
    return rc;
}

__attribute__((visibility("default"))) void *aligned_alloc(std::size_t alignment, std::size_t size) noexcept
{
    if (!ensureInit())
        return bootstrapAlloc(size, alignment);
    if (t_inHook > 0)
        return g_real.aligned_alloc(alignment, size);
    void *ptr;
    {
        HookGuard guard;
        ptr = g_real.aligned_alloc(alignment, size);
    }
    if (ptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(usableSize(ptr));
    return ptr;
}

__attribute__((visibility("default"))) void *memalign(std::size_t alignment, std::size_t size) noexcept
{
    if (!ensureInit())
        return bootstrapAlloc(size, alignment);
    if (t_inHook > 0)
        return g_real.memalign(alignment, size);
    void *ptr;
    {
        HookGuard guard;
        ptr = g_real.memalign(alignment, size);
    }
    if (ptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(usableSize(ptr));
    return ptr;
}

__attribute__((visibility("default"))) void *valloc(std::size_t size) noexcept
{
    if (!ensureInit())
        return bootstrapAlloc(size, 4096);
    if (t_inHook > 0)
        return g_real.valloc(size);
    void *ptr;
    {
        HookGuard guard;
        ptr = g_real.valloc(size);
    }
    if (ptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(usableSize(ptr));
    return ptr;
}

__attribute__((visibility("default"))) void *pvalloc(std::size_t size) noexcept
{
    if (!ensureInit())
        return bootstrapAlloc(size, 4096);
    if (t_inHook > 0)
        return g_real.pvalloc(size);
    void *ptr;
    {
        HookGuard guard;
        ptr = g_real.pvalloc(size);
    }
    if (ptr && g_counting.load(std::memory_order_relaxed))
        recordAlloc(usableSize(ptr));
    return ptr;
}

}

#elif defined(HIKARI_PERF_COUNTER_WINDOWS)

void *operator new(std::size_t size)
{
    return allocThrowing(size);
}

void *operator new[](std::size_t size)
{
    return allocThrowing(size);
}

void *operator new(std::size_t size, const std::nothrow_t &) noexcept
{
    return allocUnaligned(size);
}

void *operator new[](std::size_t size, const std::nothrow_t &) noexcept
{
    return allocUnaligned(size);
}

void *operator new(std::size_t size, std::align_val_t alignment)
{
    return allocAlignedThrowing(size, alignment);
}

void *operator new[](std::size_t size, std::align_val_t alignment)
{
    return allocAlignedThrowing(size, alignment);
}

void *operator new(std::size_t size, std::align_val_t alignment, const std::nothrow_t &) noexcept
{
    return allocAligned(size, alignment);
}

void *operator new[](std::size_t size, std::align_val_t alignment, const std::nothrow_t &) noexcept
{
    return allocAligned(size, alignment);
}

void operator delete(void *ptr) noexcept
{
    freeUnaligned(ptr);
}

void operator delete[](void *ptr) noexcept
{
    freeUnaligned(ptr);
}

void operator delete(void *ptr, std::size_t) noexcept
{
    freeUnaligned(ptr);
}

void operator delete[](void *ptr, std::size_t) noexcept
{
    freeUnaligned(ptr);
}

void operator delete(void *ptr, const std::nothrow_t &) noexcept
{
    freeUnaligned(ptr);
}

void operator delete[](void *ptr, const std::nothrow_t &) noexcept
{
    freeUnaligned(ptr);
}

void operator delete(void *ptr, std::align_val_t alignment) noexcept
{
    freeAligned(ptr, alignment);
}

void operator delete[](void *ptr, std::align_val_t alignment) noexcept
{
    freeAligned(ptr, alignment);
}

void operator delete(void *ptr, std::size_t, std::align_val_t alignment) noexcept
{
    freeAligned(ptr, alignment);
}

void operator delete[](void *ptr, std::size_t, std::align_val_t alignment) noexcept
{
    freeAligned(ptr, alignment);
}

void operator delete(void *ptr, std::align_val_t alignment, const std::nothrow_t &) noexcept
{
    freeAligned(ptr, alignment);
}

void operator delete[](void *ptr, std::align_val_t alignment, const std::nothrow_t &) noexcept
{
    freeAligned(ptr, alignment);
}

#endif

namespace hikari::perf {

HeapCounterMode heapCounterMode()
{
#if defined(HIKARI_PERF_COUNTER_GLIBC)
    return HeapCounterMode::Process;
#elif defined(HIKARI_PERF_COUNTER_WINDOWS)
    return HeapCounterMode::CppOnly;
#else
    return HeapCounterMode::Off;
#endif
}

void startHeapCounting()
{
    if (heapCounterMode() == HeapCounterMode::Off)
        return;
    g_counting.store(false, std::memory_order_seq_cst);
    g_live.store(0, std::memory_order_seq_cst);
    g_peak.store(0, std::memory_order_seq_cst);
    g_counting.store(true, std::memory_order_seq_cst);
}

void stopHeapCounting()
{
    g_counting.store(false, std::memory_order_seq_cst);
}

void resetHeapPeak()
{
    const auto live = g_live.load(std::memory_order_seq_cst);
    g_peak.store(live > 0 ? live : 0, std::memory_order_seq_cst);
}

std::uint64_t heapCurrentBytes()
{
    const auto live = g_live.load(std::memory_order_seq_cst);
    return live > 0 ? static_cast<std::uint64_t>(live) : 0;
}

std::uint64_t heapPeakBytes()
{
    const auto peak = g_peak.load(std::memory_order_seq_cst);
    return peak > 0 ? static_cast<std::uint64_t>(peak) : 0;
}

}
