#include "hikari-foundation-bridge/src/lib.rs.h"
#include "rust/cxx.h"

#include <gtest/gtest.h>

#include <string>

TEST(RustBridge, ReportsTheRustcRelease)
{
    const std::string release(hikari::rust::rustc_release());
    EXPECT_FALSE(release.empty());
    EXPECT_EQ(release.find_first_not_of("0123456789."), std::string::npos) << release;
}

TEST(RustBridge, APanicBecomesARustErrorWithItsMessage)
{
    try {
        hikari::rust::panic_inside_guard("from C++");
        FAIL() << "the panic did not reach C++ as rust::Error";
    } catch (const rust::Error &error) {
        EXPECT_STREQ(error.what(), "Rust panicked: from C++");
    }
}
