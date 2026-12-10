#include "freed_memory.h"

#include <gtest/gtest.h>

#include <atomic>
#include <chrono>
#include <cstdlib>
#include <thread>
#include <vector>

#include <sys/wait.h>

namespace freed_memory = hikari::ui::freed_memory;

namespace {

[[noreturn]] void exitWithArenasOfEightAllocatingThreads()
{
    std::atomic<bool> stop = false;
    std::vector<std::jthread> workers;
    for (int i = 0; i < 8; ++i)
        workers.emplace_back([&stop] {
            std::vector<void *> held;
            while (!stop) {
                for (std::size_t k = 0; k < 64; ++k)
                    held.push_back(std::malloc(64 + k * 997 % 70000));
                for (void *p : held)
                    std::free(p);
                held.clear();
            }
        });
    int arenas = 0;
    const auto until = std::chrono::steady_clock::now() + std::chrono::seconds(2);
    while (std::chrono::steady_clock::now() < until && (arenas = freed_memory::arenas()) <= 2)
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    stop = true;
    workers.clear();
    std::_Exit(arenas);
}

bool exitedWithMoreThanTwo(int status)
{
    return WIFEXITED(status) && WEXITSTATUS(status) > 2;
}

bool exitedWithOneOrTwo(int status)
{
    return WIFEXITED(status) && WEXITSTATUS(status) >= 1 && WEXITSTATUS(status) <= 2;
}

class FreedMemoryArenas : public testing::Test {
protected:
    void SetUp() override
    {
#if !defined(__GLIBC__)
        GTEST_SKIP() << "malloc arenas are glibc's";
#endif
        if (std::getenv("MALLOC_ARENA_MAX"))
            GTEST_SKIP() << "MALLOC_ARENA_MAX is set";
        GTEST_FLAG_SET(death_test_style, "threadsafe");
    }
};

TEST_F(FreedMemoryArenas, EightAllocatingThreadsMakeMoreThanTwoWithoutACap)
{
    EXPECT_EXIT(exitWithArenasOfEightAllocatingThreads(), exitedWithMoreThanTwo, "");
}

TEST_F(FreedMemoryArenas, ACapOfTwoKeepsEightAllocatingThreadsToTwo)
{
    EXPECT_EXIT(
        {
            freed_memory::capArenas(2);
            exitWithArenasOfEightAllocatingThreads();
        },
        exitedWithOneOrTwo, "");
}

}
