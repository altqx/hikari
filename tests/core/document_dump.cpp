#include "document_dump.h"

#include <cstdint>
#include <map>
#include <string_view>
#include <type_traits>

namespace hikari::core::testing {

namespace {

class Dump {
public:
    std::string out;

    void quoted(std::u8string_view text)
    {
        out += '"';
        for (const char8_t c : text) {
            const auto byte = static_cast<unsigned char>(c);
            if (byte < 0x20 || byte >= 0x7f || byte == '"' || byte == '\\') {
                static constexpr char hex[] = "0123456789abcdef";
                out += "\\x";
                out += hex[byte >> 4];
                out += hex[byte & 0xf];
            } else {
                out += static_cast<char>(byte);
            }
        }
        out += '"';
    }

    void field(std::string_view name) { (out += ' ') += name, out += '='; }

    void text(std::string_view name, std::u8string_view value)
    {
        field(name);
        quoted(value);
    }

    void number(std::string_view name, std::int64_t value)
    {
        field(name);
        out += std::to_string(value);
    }

    void unsignedNumber(std::string_view name, std::uint64_t value)
    {
        field(name);
        out += std::to_string(value);
    }

    void flag(std::string_view name, bool value)
    {
        field(name);
        out += value ? '1' : '0';
    }

    void span(std::string_view name, const SourceSpan &s)
    {
        field(name);
        out += std::to_string(s.offset) + '+' + std::to_string(s.length) + '+' + std::to_string(s.terminatorLength);
    }

    void list(std::string_view name, const std::vector<std::u8string> &values)
    {
        field(name);
        out += '[';
        for (std::size_t i = 0; i < values.size(); ++i) {
            if (i > 0)
                out += ',';
            quoted(values[i]);
        }
        out += ']';
    }

    std::uint64_t numberedInOrderOfAppearance(std::uint64_t version)
    {
        if (version == 0)
            return 0;
        return m_versions.try_emplace(version, m_versions.size() + 1).first->second;
    }

private:
    std::map<std::uint64_t, std::uint64_t> m_versions;
};

std::string_view kindName(SectionKind kind)
{
    switch (kind) {
    case SectionKind::Preamble: return "preamble";
    case SectionKind::ScriptInfo: return "script-info";
    case SectionKind::Styles: return "styles";
    case SectionKind::SsaStyles: return "ssa-styles";
    case SectionKind::Events: return "events";
    case SectionKind::Fonts: return "fonts";
    case SectionKind::Graphics: return "graphics";
    case SectionKind::Unknown: return "unknown";
    case SectionKind::Hikari: return "hikari";
    case SectionKind::Cues: return "cues";
    case SectionKind::AegisubExtradata: return "aegisub-extradata";
    }
    return "?";
}

std::string_view markerName(GroupMarker marker)
{
    switch (marker) {
    case GroupMarker::None: return "none";
    case GroupMarker::Description: return "description";
    case GroupMarker::Opened: return "opened";
    case GroupMarker::Closed: return "closed";
    }
    return "?";
}

std::string_view visibilityName(LineVisibility visibility)
{
    switch (visibility) {
    case LineVisibility::Visible: return "visible";
    case LineVisibility::Hidden: return "hidden";
    case LineVisibility::VisibleBlock: return "visible-block";
    }
    return "?";
}

std::string_view severityName(Diagnostic::Severity severity)
{
    switch (severity) {
    case Diagnostic::Severity::Info: return "info";
    case Diagnostic::Severity::Warning: return "warning";
    case Diagnostic::Severity::Error: return "error";
    }
    return "?";
}

std::string_view diagnosticName(Diagnostic::Kind kind)
{
    switch (kind) {
    case Diagnostic::Kind::InvalidUtf8: return "invalid-utf8";
    case Diagnostic::Kind::UnsupportedEncoding: return "unsupported-encoding";
    case Diagnostic::Kind::MalformedTime: return "malformed-time";
    case Diagnostic::Kind::MalformedEvent: return "malformed-event";
    case Diagnostic::Kind::MalformedPair: return "malformed-pair";
    case Diagnostic::Kind::RepeatedSection: return "repeated-section";
    case Diagnostic::Kind::UnknownSection: return "unknown-section";
    case Diagnostic::Kind::SsaStyles: return "ssa-styles";
    }
    return "?";
}

std::string_view formatName(SubtitleFormat format)
{
    switch (format) {
    case SubtitleFormat::Ass: return "ass";
    case SubtitleFormat::Srt: return "srt";
    case SubtitleFormat::TMPlayer: return "tmplayer";
    case SubtitleFormat::MicroDvd: return "microdvd";
    case SubtitleFormat::Mpl2: return "mpl2";
    case SubtitleFormat::PlainText: return "plain-text";
    }
    return "?";
}

void optionalFrame(Dump &d, std::string_view name, const std::optional<std::int64_t> &frame)
{
    if (frame)
        d.number(name, *frame);
}

void line(Dump &d, const LineRecord &l)
{
    d.out += "  line";
    d.unsignedNumber("id", l.id.value);
    d.flag("comment", l.comment);
    d.flag("unparsed", l.unparsed);
    d.text("layer", l.layer.lexeme);
    d.number("layer-value", l.layer.value);
    d.text("start", l.start.lexeme);
    d.number("start-us", l.start.value.microseconds());
    d.text("end", l.end.lexeme);
    d.number("end-us", l.end.value.microseconds());
    d.text("style", l.style);
    d.text("actor", l.actor);
    d.flag("bookmark", l.bookmark);
    d.field("visibility");
    d.out += visibilityName(l.visibility);
    d.field("group");
    d.out += markerName(l.group);
    d.field("outer-groups");
    d.out += '[';
    for (std::size_t i = 0; i < l.outerGroups.size(); ++i) {
        if (i > 0)
            d.out += ',';
        d.out += markerName(l.outerGroups[i]);
    }
    d.out += ']';
    d.text("margin-l", l.marginLeft.lexeme);
    d.number("margin-l-value", l.marginLeft.value);
    d.text("margin-r", l.marginRight.lexeme);
    d.number("margin-r-value", l.marginRight.value);
    d.text("margin-v", l.marginVertical.lexeme);
    d.number("margin-v-value", l.marginVertical.value);
    d.text("effect", l.effect);
    d.text("text", l.text);
    d.span("span", l.span);
    d.flag("edited", l.edited);
    d.flag("inserted", l.inserted);
    if (l.cueNumber)
        d.text("cue", *l.cueNumber);
    optionalFrame(d, "start-frame", l.startFrame);
    optionalFrame(d, "end-frame", l.endFrame);
    if (l.originalSpan)
        d.span("original-span", *l.originalSpan);
    d.text("translation", l.translation);
    d.flag("unconfirmed", l.unconfirmed);
    d.unsignedNumber("change", d.numberedInOrderOfAppearance(l.changeVersion));
    d.unsignedNumber("generated-from", l.generatedFrom.value);
    d.field("extradata-ids");
    d.out += '[';
    for (std::size_t i = 0; i < l.extradataIds.size(); ++i) {
        if (i > 0)
            d.out += ',';
        d.out += std::to_string(l.extradataIds[i]);
    }
    d.out += ']';
    d.field("extra");
    d.out += '[';
    for (std::size_t i = 0; i < l.extra.size(); ++i) {
        if (i > 0)
            d.out += ',';
        d.quoted(l.extra[i].key);
        d.out += ':';
        d.quoted(l.extra[i].value);
    }
    d.out += "]\n";
}

void record(Dump &d, const Record &r)
{
    std::visit(
        [&d](const auto &rec) {
            using T = std::decay_t<decltype(rec)>;
            if constexpr (std::is_same_v<T, LineRecord>) {
                line(d, rec);
            } else if constexpr (std::is_same_v<T, StyleRecord>) {
                d.out += "  style";
                d.text("name", rec.name);
                d.list("fields", rec.fields);
                d.span("span", rec.span);
                d.flag("inserted", rec.inserted);
                d.flag("edited", rec.edited);
                d.out += '\n';
            } else if constexpr (std::is_same_v<T, PropertyRecord>) {
                d.out += "  property";
                d.text("key", rec.key);
                d.text("value", rec.value);
                d.span("span", rec.span);
                d.flag("edited", rec.edited);
                d.flag("inserted", rec.inserted);
                d.out += '\n';
            } else if constexpr (std::is_same_v<T, FormatRecord>) {
                d.out += "  format";
                d.list("fields", rec.fields);
                d.span("span", rec.span);
                d.out += '\n';
            } else {
                d.out += "  opaque";
                d.span("span", rec.span);
                if (rec.inserted)
                    d.text("inserted", *rec.inserted);
                d.out += '\n';
            }
        },
        r);
}

}

std::string dumpDocument(const Document &document, std::span<const Diagnostic> diagnostics)
{
    Dump d;
    d.out += "document";
    d.field("format");
    d.out += formatName(document.format());
    d.field("encoding");
    d.out += document.source().encoding == TextEncoding::Utf8WithBom ? "utf8-bom" : "utf8";
    d.unsignedNumber("source-bytes", document.source().bytes.size());
    if (const auto &rate = document.frameRate()) {
        d.field("frame-rate");
        d.out += std::to_string(rate->framesPerSecond().numerator()) + '/' +
                 std::to_string(rate->framesPerSecond().denominator());
    }
    d.out += '\n';
    for (const ExtradataEntry &entry : document.extradata()) {
        d.out += "extradata";
        d.unsignedNumber("id", entry.id);
        d.text("key", entry.data.key);
        d.text("value", entry.data.value);
        d.out += '\n';
    }
    for (const Section &section : document.sections()) {
        d.out += "section";
        d.field("kind");
        d.out += kindName(section.kind);
        d.text("header", section.header);
        if (section.headerSpan)
            d.span("header-span", *section.headerSpan);
        d.out += '\n';
        for (const Record &r : section.records)
            record(d, r);
    }
    for (const Diagnostic &diagnostic : diagnostics) {
        d.out += "diagnostic";
        d.field("severity");
        d.out += severityName(diagnostic.severity);
        d.field("kind");
        d.out += diagnosticName(diagnostic.kind);
        d.unsignedNumber("offset", diagnostic.byteOffset);
        d.text("excerpt", diagnostic.excerpt);
        d.out += '\n';
    }
    return d.out;
}

}
