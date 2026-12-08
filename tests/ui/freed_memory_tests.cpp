#include "freed_memory.h"

#include <gtest/gtest.h>

#include <barrier>
#include <cstdlib>
#include <thread>
#include <vector>

#include <sys/wait.h>

namespace freed_memory = hikari::ui::freed_memory;

namespace {

[[noreturn]] void exitWithArenasOfEightAllocatingThreads()
{
    constexpr int threads = 8;
    std::barrier allocated(threads + 1);
    std::barrier counted(threads + 1);
    std::vector<std::jthread> workers;
    for (int i = 0; i < threads; ++i)
        workers.emplace_back([&] {
            void *held = std::malloc(4096);
            allocated.arrive_and_wait();
            counted.arrive_and_wait();
            std::free(held);
        });
    allocated.arrive_and_wait();
    const int arenas = freed_memory::arenas();
    counted.arrive_and_wait();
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
