#include "hikari-ffms2-bridge/src/lib.rs.h"
#include "rust/cxx.h"

#include <gtest/gtest.h>

#include <string>
#include <vector>

namespace {

std::vector<std::string> checkNames()
{
    std::vector<std::string> names;
    for (const auto &name : hikari::rust::ffms2::check_names())
        names.emplace_back(name);
    return names;
}

class Ffms2Bridge : public ::testing::TestWithParam<std::string> {};

TEST_P(Ffms2Bridge, PassesOnTheFixtures)
{
    try {
        hikari::rust::ffms2::run_check(GetParam(), HIKARI_MEDIA_FIXTURES, HIKARI_WEBM_FIXTURES);
    } catch (const ::rust::Error &e) {
        FAIL() << e.what();
    }
}

INSTANTIATE_TEST_SUITE_P(Checks, Ffms2Bridge, ::testing::ValuesIn(checkNames()),
                         [](const ::testing::TestParamInfo<std::string> &info) { return info.param; });

}
