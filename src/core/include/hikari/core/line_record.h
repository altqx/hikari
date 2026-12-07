#pragma once

#include "hikari/core/time.h"

#include <cstddef>
#include <cstdint>
#include <optional>
#include <span>
#include <string>
#include <vector>

namespace hikari::core {

// Byte range of a record in the source, excluding its final line terminator.
// Usually one physical line; an SRT cue spans its number, timing and text lines.
struct SourceSpan {
    std::size_t offset = 0;
    std::size_t length = 0;
    std::size_t terminatorLength = 0; // 0 (last line), 1 (LF or CR) or 2 (CRLF)
    bool operator==(const SourceSpan &) const = default;
};

enum class TextEncoding {
    Utf8,
    Utf8WithBom,
};

struct SourceText {
    std::vector<std::byte> bytes; // immutable original input
    TextEncoding encoding = TextEncoding::Utf8;
};

// The input bytes as a Document holds them, shared by its copies.
struct SourceView {
    std::span<const std::byte> bytes;
    TextEncoding encoding = TextEncoding::Utf8;
};

// Stable within a Document's lifetime; not a row number, never serialized.
struct LineId {
    std::uint64_t value = 0;
    auto operator<=>(const LineId &) const = default;
};

// The value is read positionally; the lexeme is kept.
struct TimeField {
    std::u8string lexeme;
    DocumentTime value;
    bool operator==(const TimeField &) const = default;
};

// The value is read like C atoi.
struct IntField {
    std::u8string lexeme;
    std::int64_t value = 0;
    bool operator==(const IntField &) const = default;
};

// Actor-field markers: on load only the first marker kind found is removed.
enum class LineVisibility { Visible, Hidden, VisibleBlock };
enum class GroupMarker { None, Description, Opened, Closed };

// One [Aegisub Extradata] value, e.g. ("_aegi_folddata", "0;0;1").
struct Extradata {
    std::u8string key;
    std::u8string value;
    bool operator==(const Extradata &) const = default;
};

struct ExtradataEntry {
    std::uint32_t id = 0;
    Extradata data;
    bool operator==(const ExtradataEntry &) const = default;
};

struct LineRecord {
    LineId id;
    bool comment = false;   // ASS Comment: rather than Dialogue:
    // Not readable as an ASS event: the whole line is the text, zero times, Default style.
    bool unparsed = false;
    IntField layer;
    TimeField start;
    TimeField end;
    std::u8string style;
    std::u8string actor;    // trimmed, without the marker kind the loader removed
    bool bookmark = false;
    LineVisibility visibility = LineVisibility::Visible;
    GroupMarker group = GroupMarker::None;
    // The [tree_opened] / [tree_closed] markers written before `group`, one per enclosing line group, outermost first.
    std::vector<GroupMarker> outerGroups;
    IntField marginLeft;
    IntField marginRight;
    IntField marginVertical;
    std::u8string effect;
    std::u8string text;     // trimmed; raw bytes stay in the span
    SourceSpan span;        // where the record came from; its terminator is reused on save
    bool edited = false;    // the span no longer describes the record; regenerate on save
    // No source bytes (an empty span at its position); saved with the previous record's newline.
    bool inserted = false;
    std::optional<std::u8string> cueNumber; // SRT: the authored cue number line, if any
    // MicroDVD: start/end stay zero until the Document's frame rate is set.
    std::optional<std::int64_t> startFrame;
    std::optional<std::int64_t> endFrame;
    // TLMode pair: the original line ("TLMode Style") and its translation read as one Line; text is
    // the original's, other fields the translation line's. span covers both, originalSpan the original.
    std::optional<SourceSpan> originalSpan;
    std::u8string translation; // empty: untranslated
    bool unconfirmed = false;  // written as the effect "\fD"
    // Unique per changed copy (0: unchanged since loading), so a save marks exactly the saved copies.
    std::uint64_t changeVersion = 0;
    // The karaoke Line a templater run generated this one from; 0: none. Saved by markGeneratedLines.
    LineId generatedFrom;
    // The "{=1=2}" ids before the text as loaded, kept on save while they still name exactly `extra`.
    std::vector<std::uint32_t> extradataIds;
    // The values those ids name, in their order; the text never carries them.
    std::vector<Extradata> extra;
    bool operator==(const LineRecord &) const = default;
};

}
