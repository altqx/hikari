#pragma once

// Records keep authored order and link to their exact source bytes.

#include "hikari/core/line_record.h"
#include "hikari/core/time.h"

#include <cstddef>
#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <variant>
#include <vector>

namespace hikari::core {

// Changed gives the Line a new changeVersion; Kept leaves it; Restored takes
// the one the edit sets, as when a Line goes back to an earlier copy.
enum class ChangeMark { Changed, Kept, Restored };
// A version no other changed Line has (process-wide).
std::uint64_t newChangeVersion();

struct StyleRecord {
    std::u8string name;
    std::vector<std::u8string> fields; // positional fields after "Style:", untrimmed
    SourceSpan span;
    bool inserted = false; // added in the editor: written as "Style: " + fields
    bool edited = false;   // changed in the editor: written as "Style: " + fields in place
};

struct PropertyRecord {
    std::u8string key;   // trimmed text before the first ':' (in [Hikari], the first '=')
    std::u8string value; // trimmed text after it
    SourceSpan span;
    bool edited = false;   // written as "key: value"
    bool inserted = false; // added in the editor
};

struct FormatRecord {
    std::vector<std::u8string> fields; // declaration retained; parsing stays positional
    SourceSpan span;
};

// Anything kept verbatim: blank lines, ';' comments, embedded font/graphic
// payload, unknown-section content, and lines that failed to parse.
struct OpaqueRecord {
    SourceSpan span;
    std::optional<std::u8string> inserted; // added in the editor: written as this line
};

using Record = std::variant<LineRecord, StyleRecord, PropertyRecord, FormatRecord, OpaqueRecord>;

enum class SectionKind {
    Preamble,   // content before the first header
    ScriptInfo,
    Styles,     // [V4+ Styles]
    SsaStyles,  // [V4 Styles]: SSA, converted by a separate explicit operation
    Events,
    Fonts,
    Graphics,
    Unknown,    // retained untouched
    Hikari,     // [Hikari]: HikariSub's own "key=value" lines
    Cues,       // the single body of a sectionless format (SRT)
    AegisubExtradata, // [Aegisub Extradata]: kept verbatim; its entries are also read into the Document
};

enum class AttachmentKind { Font, Graphic };

struct Section {
    SectionKind kind = SectionKind::Preamble;
    std::u8string header;            // as authored, e.g. "[Events]"; empty for the preamble
    std::optional<SourceSpan> headerSpan;
    std::vector<Record> records;
};

struct Diagnostic {
    enum class Severity { Info, Warning, Error };
    enum class Kind {
        InvalidUtf8,         // line kept as opaque bytes
        UnsupportedEncoding, // e.g. a UTF-16 byte-order mark; content kept as bytes
        MalformedTime,       // non-canonical time lexeme; positional value used
        MalformedEvent,      // not readable as an ASS event; kept as a plain-text Line
        MalformedPair,       // TLMode original without a readable translation line
        RepeatedSection,     // a section kind seen again; both kept in order
        UnknownSection,      // header not recognized; kept untouched
        SsaStyles,           // [V4 Styles] present; conversion is a separate operation
    };
    Severity severity = Severity::Info;
    Kind kind = Kind::InvalidUtf8;
    std::size_t byteOffset = 0;
    std::u8string excerpt;
};

// Values match HikariSub legacy's format codes.
enum class SubtitleFormat { Ass = 1, Srt, TMPlayer, MicroDvd, Mpl2, PlainText = 0 };

class Document {
public:
    Document();
    ~Document();
    Document(const Document &other);
    Document &operator=(const Document &other);
    Document(Document &&other) noexcept;
    Document &operator=(Document &&other) noexcept;

    SourceView source() const;
    // Valid until the Document changes.
    const std::vector<Section> &sections() const;

    // Lines in document order across all Events sections.
    std::vector<const LineRecord *> lines() const;
    // Null when no Line has this id. Valid until the Document changes.
    const LineRecord *line(LineId id) const;
    // The Line's 0-based place among all Lines.
    std::optional<std::size_t> row(LineId id) const;

    // Replaces one Line's text. The record's source span becomes stale and the
    // Line is regenerated on save; every other record keeps its exact bytes.
    // Returns false when no Line has this id.
    bool setLineText(LineId id, std::u8string text);
    // Sets a Line's Unconfirmed state; like setLineText, the Line is regenerated.
    bool setLineUnconfirmed(LineId id, bool unconfirmed);
    // Without touching its fields or source bytes. False when no Line has this id.
    bool markLineChanged(LineId id);
    // Changes any fields of one Line; the Line is then regenerated on save.
    // Every mutation marks the Line changed unless `mark` is Kept.
    bool editLine(LineId id, const std::function<void(LineRecord &)> &change, ChangeMark mark = ChangeMark::Changed);
    // Inserts a new Line right after `after`, in the same section. Returns its
    // id, or nullopt when `after` is unknown. Kept: the record's own changeVersion stays.
    std::optional<LineId> insertLineAfter(LineId after, LineRecord line, ChangeMark mark = ChangeMark::Changed);
    // Inserts a new Line right before `before`, in the same section.
    std::optional<LineId> insertLineBefore(LineId before, LineRecord line, ChangeMark mark = ChangeMark::Changed);
    // Appends a new Line at the end of the last Events section; nullopt when
    // the Document has none.
    std::optional<LineId> appendLine(LineRecord line, ChangeMark mark = ChangeMark::Changed);
    // Removes a Line (its source bytes are no longer written). False when no
    // Line has this id.
    bool removeLine(LineId id);
    // Removes every Line `remove` picks, in one pass; how many were removed.
    std::size_t removeLinesIf(const std::function<bool(const LineRecord &)> &remove);
    // Moves a Line, keeping its id and source bytes, before `before`, or to
    // the end of the last Events section when `before` is nullopt. False when
    // either Line is unknown or they are the same Line.
    bool moveLine(LineId id, std::optional<LineId> before);
    // Calls `change` on every Line in order; each Line it returns true for is marked as editLine marks it.
    std::size_t editLines(const std::function<bool(LineRecord &)> &change);
    // The Lines become `order`: an id keeps that Line, a record is a new Line. Placed one at a time from
    // the front, a Line already next stays, another moves before the Line now next, and a new one goes
    // right after the one before it (or as insertLineBefore the first Line, or appendLine when there is
    // none). Linear in the record count. False, changing nothing, unless every Line is listed once.
    bool arrangeLines(std::vector<std::variant<LineId, LineRecord>> order);

    // The last value for key.
    std::optional<std::u8string> scriptInfo(std::u8string_view key) const;
    // Replaces the key's (last) value, or adds it after the last property. An ASS Document without
    // Script Info gets one at the top; false for other formats.
    bool setScriptInfo(std::u8string_view key, std::u8string value);
    // False when absent.
    bool removeScriptInfo(std::u8string_view key);
    // After the last Style; `fields` positional, name first. False without a Styles section.
    bool appendStyle(std::vector<std::u8string> fields);
    // The first Style of that name.
    bool removeStyle(std::u8string_view name);
    // `index` in document order (as decodeStyles lists them); `fields` positional, name first.
    // False when there is no such Style.
    bool editStyle(std::size_t index, std::vector<std::u8string> fields);
    // The Styles become `slots` in order. A slot with `from` (document order) keeps that Style's bytes
    // unless `fields` are given; without `from` it is new. Slots fill existing positions, extras go
    // after the last Style, Styles beyond the slots are removed. False without a Styles section or
    // for an unknown `from`.
    struct StyleSlot {
        std::optional<std::size_t> from;
        std::optional<std::vector<std::u8string>> fields;
    };
    bool rearrangeStyles(const std::vector<StyleSlot> &slots);
    // As rearrangeStyles, for Script Info properties (`from` counts across sections; extras go after
    // the last section's last property). Comments and blank lines stay. False without a Script Info
    // section or for an unknown `from`.
    struct PropertySlot {
        std::optional<std::size_t> from;
        std::optional<std::pair<std::u8string, std::u8string>> property;
    };
    bool rearrangeScriptInfo(const std::vector<PropertySlot> &slots);

    // [Hikari] lines are "key=value": without ':', loaders that read any line with one as Script
    // Info pass over them. The last value for key, valid until the Document changes.
    std::optional<std::u8string_view> hikariProperty(std::u8string_view key) const;
    // Replaces the key's (last) value or adds it to the last [Hikari] section. A new section goes
    // before trailing [Fonts]/[Graphics] (libass reads any line after [Fonts] as font data). False
    // for formats other than ASS.
    bool setHikariProperty(std::u8string_view key, std::u8string value);

    // An ASS attachment ("fontname:" in [Fonts], "filename:" in [Graphics]) after the last one of its
    // kind, or in a section of its own at the end. False for formats other than ASS.
    bool addAttachment(AttachmentKind kind, std::u8string_view name, const std::vector<std::byte> &bytes);
    // `index` as attachments() lists them; a section left without attachments goes. False when absent.
    bool removeAttachment(std::size_t index);

    // [Aegisub Project Garbage] "Key: Value" lines, as Aegisub 3.5.1 keeps its project properties; a
    // section inside embedded data is data. The last value for key.
    std::optional<std::u8string> projectGarbage(std::u8string_view key) const;
    // Replaces the key's (last) value or adds it to the section, which is added after Script Info when
    // there is none. False for formats other than ASS.
    bool setProjectGarbage(std::u8string_view key, std::u8string value);
    // False when absent. A section this Document added goes when its last key does.
    bool removeProjectGarbage(std::u8string_view key);

    // Every [Aegisub Extradata] entry as loaded, unused ones too. Lines carry their values by copy.
    const std::vector<ExtradataEntry> &extradata() const;

    SubtitleFormat format() const;
    // MicroDVD frame rate for this Document only; nullopt while unknown.
    const std::optional<FrameRate> &frameRate() const;
    // Sets the rate and resolves every frame-timed Line's start/end from its
    // authored frames, exactly (nearest microsecond). Other Documents are untouched.
    void setFrameRate(FrameRate rate);

private:
    friend struct DocumentBuilder;
    friend struct DocumentCoreAccess;
    struct Impl;
    std::unique_ptr<Impl> m_impl;
};

struct LoadResult {
    Document document;
    std::vector<Diagnostic> diagnostics;
};

}
