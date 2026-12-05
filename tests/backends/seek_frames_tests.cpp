#include "hikari/backends/seek_frames.h"

#include <gtest/gtest.h>

using hikari::backends::answersSeek;
using hikari::backends::SeekFrame;

namespace {

constexpr std::int64_t kFrameUs = 41'708;

SeekFrame at(std::int64_t ms)
{
    return {ms * 1000, kFrameUs};
}

}

TEST(SeekFrames, TheSoughtFrameAnswers)
{
    EXPECT_TRUE(answersSeek(at(10'010), 10'010'000, 2'000'000));
    EXPECT_TRUE(answersSeek(at(10'052), 10'010'000, 2'000'000));
}

TEST(SeekFrames, AFrameFromBeforeAForwardSeekDoesNot)
{
    EXPECT_FALSE(answersSeek(at(2'042), 10'010'000, 2'000'000));
    EXPECT_FALSE(answersSeek(at(9'900), 10'010'000, 2'000'000));
}

TEST(SeekFrames, AFrameSomeFramesPastAForwardSeekAnswers)
{
    EXPECT_TRUE(answersSeek(at(10'093), 10'010'000, 2'000'000));
    EXPECT_TRUE(answersSeek(at(10'427), 10'010'000, 2'000'000));
}

TEST(SeekFrames, AFrameFromBeforeABackwardSeekDoesNot)
{
    EXPECT_FALSE(answersSeek(at(20'000), 10'010'000, 20'000'000));
    EXPECT_FALSE(answersSeek(at(20'042), 10'010'000, 20'000'000));
}

TEST(SeekFrames, AFrameSomeFramesPastABackwardSeekAnswers)
{
    EXPECT_TRUE(answersSeek(at(10'093), 10'010'000, 20'000'000));
}

TEST(SeekFrames, WithoutAnEarlierFrameAnyFrameFromTheTargetOnAnswers)
{
    EXPECT_FALSE(answersSeek(at(0), 10'010'000, std::nullopt));
    EXPECT_TRUE(answersSeek(at(10'093), 10'010'000, std::nullopt));
}
