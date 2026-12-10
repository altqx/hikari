#pragma once

#include "hikari/application/edit_session.h"
#include "hikari/application/grid_commands.h"
#include "hikari/application/automation_services.h"
#include "hikari/application/legacy_timebase.h"
#include "hikari/application/resample.h"

#include <expected>
#include <functional>
#include <optional>
#include <string>
#include <vector>

namespace hikari::application {

// With exactly one shown selected Line, it ends at the end time of the frame
// at the video time (to centiseconds) and a copy starts there, after it. The
// time is not checked against the Line.
std::expected<void, CommandRefusal> splitAtVideoTime(EditSession &session, const LegacyTimebase &timebase,
                                                     std::int64_t videoMs, const LineVisible &visible = {});

// A raw ASS text split at `cursor` (UTF-16; inside a tag block or a \N, \n or \h it moves past
// it): the first half is the text before, the second the text after with a block of every tag
// in effect there first, as the tag-block split carries them. Spaces, \N, \n and \h at the cut
// are trimmed. The characters are the visible ones: graphemes outside tag blocks and drawings,
// \h counting one and \N and \n none. Nothing when either half has no visible text but spaces.
struct CursorSplit {
    std::u8string first, second;
    std::size_t firstCharacters = 0, secondCharacters = 0;
};
std::optional<CursorSplit> splitTextAt(std::u16string_view text, std::size_t cursor);
// The Line keeps the first half of its text and a copy after it gets the second (splitTextAt),
// in one step; the selection stays. Estimate ends the Line and starts the copy at the share of
// its duration its visible characters have (to the nearest centisecond); Keep leaves both with
// the Line's times; Video uses the end time of the frame at `videoMs`, clamped to the Line's
// first and last frame (to centiseconds), and needs a timebase.
enum class SplitTimes { Estimate, Keep, Video };
std::expected<void, CommandRefusal> splitAtCursor(EditSession &session, core::LineId line, std::size_t cursor,
                                                  SplitTimes times, const LegacyTimebase &timebase = {},
                                                  std::int64_t videoMs = 0);
// Each shown selected Line becomes one Line per frame from the frame at its
// Start to the one before the frame at its End (to centiseconds); a \move
// becomes the \pos it has at each frame's time. Needs an exact (indexed)
// timebase. Bake also gives each frame the \t, \fad and \fade values it has
// reached (bakeAnimations).
enum class FrameAnimations { Keep, Bake };
std::expected<void, CommandRefusal> splitIntoFrames(EditSession &session, const LegacyTimebase &timebase,
                                                    FrameAnimations animations, const LineVisible &visible = {});
// One Line's frames as splitIntoFrames makes them; `styles` empty: Keep.
std::vector<core::LineRecord> lineFrames(const core::LineRecord &line, const LegacyTimebase &timebase,
                                         const std::vector<core::StyleValues> &styles, Resolution resolution);

// Each shown selected Line becomes pieces of at most `count` frames (or
// seconds, ending on frame starts when there is a timebase), the first
// keeping the Line's start and the last its end. Each piece's \move, \t and
// \fad times are moved to its own start (retimeAnimations). Frames need a
// timebase.
enum class SplitUnit { Frames, Seconds };
std::expected<void, CommandRefusal> splitEvery(EditSession &session, const LegacyTimebase &timebase, int count,
                                               SplitUnit unit, const LineVisible &visible = {});
std::vector<core::LineRecord> linePieces(const core::LineRecord &line, const LegacyTimebase &timebase, int count,
                                         SplitUnit unit);

// Each shown selected Line becomes one positioned Line per character, word,
// wrap (\N) or tag block, measured with its Style and tags from its \pos or
// \move, else the Style's default position, with an \org at that position
// when the Line rotates. The first piece keeps the Line. A tag block piece
// carries every tag in effect for it, and a \k delay for the syllables
// before it.
enum class SplitText { Characters, Words, Wraps, TagBlocks };
// Each segment's end offset and whether it is a word (letters, numbers, kana,
// ideographs).
using WordSegments = std::function<std::vector<std::pair<std::size_t, bool>>(std::u16string_view)>;
std::expected<void, CommandRefusal> splitByText(EditSession &session, SplitText kind, TextMeasurePort &measure,
                                                const WordSegments &words, const LineVisible &visible = {});
// Each shown selected Line with two or more karaoke syllables (Aegisub's: text before the first
// \k is one when it has text, the last is fitted to the Line's end) becomes one Line per syllable
// timed to it, carrying every tag in effect for it and no karaoke tags; the first keeps the Line.
// With `layout`, each is placed where it sat in the Line, as the tag-block split measures it. One
// step; the new Lines are selected. Refused when no Line has two syllables.
std::expected<void, CommandRefusal> splitByKaraoke(EditSession &session, TextMeasurePort *layout,
                                                   const LineVisible &visible = {});
// The width splitByText measures for raw `text` in `style`, inline \fscx \fscy \fsp \fs \fn \b \i applied.
double taggedTextWidth(TextMeasurePort &measure, const core::StyleValues &style, std::u16string_view text);

namespace legacy {
// On UTF-16 code units.
std::vector<std::u16string> splitByChar(std::u16string_view text, bool addSpaces = true);
std::vector<std::u16string> splitByWord(std::u16string_view text, const WordSegments &words);
std::vector<std::u16string> splitByWrap(std::u16string_view text);
// A piece per run of text with the blocks before it; trailing blocks join the last piece.
std::vector<std::u16string> splitByTagBlocks(std::u16string_view text);
// Three decimals, trailing zeros and point dropped.
void appendFloatText(std::u8string &out, float value);
std::u8string floatText(float value);
// The text with its first \move(...) (or \pos(...)) replaced by \pos(x,y) at
// `ms`, the move's times absolute (zero times meaning the Line's own).
std::u8string moveToPos(std::u8string_view text, std::int64_t lineStartMs, std::int64_t lineEndMs, int ms);
}

}
