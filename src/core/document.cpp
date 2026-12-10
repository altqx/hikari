#include "hikari/core/document.h"
#include "hikari/core/document_core.h"

#include "document_counters.h"
#include "text_util.h"

#include "hikari-document-bridge/src/lib.rs.h"

#include <atomic>
#include <cstring>
#include <map>

namespace hikari::core {

std::atomic<std::uint64_t> counters::documentLinesCalls{0};

namespace bridge = hikari::rust::document;

namespace {

::rust::Slice<const std::uint8_t> bytes(std::u8string_view text)
{
    return {reinterpret_cast<const std::uint8_t *>(text.data()), text.size()};
}

std::u8string text(const ::rust::Vec<std::uint8_t> &bytes)
{
    return std::u8string(reinterpret_cast<const char8_t *>(bytes.data()), bytes.size());
}

::rust::Vec<std::uint8_t> owned(std::u8string_view text)
{
    ::rust::Vec<std::uint8_t> out;
    out.reserve(text.size());
    for (const char8_t c : text)
        out.push_back(static_cast<std::uint8_t>(c));
    return out;
}

bridge::Span spanOut(const SourceSpan &span)
{
    return bridge::Span{span.offset, span.length, span.terminatorLength};
}

SourceSpan spanIn(const bridge::Span &span)
{
    return SourceSpan{span.offset, span.length, span.terminator_length};
}

::rust::Vec<bridge::Bytes> fieldsOut(const std::vector<std::u8string> &fields)
{
    ::rust::Vec<bridge::Bytes> out;
    for (const auto &field : fields)
        out.push_back(bridge::Bytes{owned(field)});
    return out;
}

std::optional<std::u8string> optionalText(const bridge::OptionalBytes &value)
{
    return value.present ? std::optional(text(value.data)) : std::nullopt;
}

const LineRecord *lineAt(std::size_t address)
{
    // MUST KILL: Rust hands out Line addresses as integers to avoid one FFI call per Line
    return reinterpret_cast<const LineRecord *>(address);
}

struct Staging {
    SourceText source;
    std::vector<Section> sections;
    std::uint64_t nextLineId = 1;
    SubtitleFormat format = SubtitleFormat::Ass;
    std::vector<ExtradataEntry> extradata;
    std::optional<FrameRate> frameRate;
};

bridge::FrameRateData frameRateIn(const std::optional<FrameRate> &rate)
{
    if (!rate)
        return {};
    return {true, rate->framesPerSecond().numerator(), rate->framesPerSecond().denominator(),
            static_cast<std::uint8_t>(rate->provenance())};
}

std::optional<FrameRate> frameRateOut(const bridge::FrameRateData &rate)
{
    if (!rate.present)
        return std::nullopt;
    const auto made = FrameRate::make(rate.numerator, rate.denominator, static_cast<Provenance>(rate.provenance));
    return made ? std::optional(*made) : std::nullopt;
}

}

struct Document::Impl {
    mutable std::optional<::rust::Box<bridge::DocumentCore>> core;
    mutable std::optional<Staging> staging;
    mutable std::optional<FrameRate> frameRate;
    mutable std::optional<std::vector<const LineRecord *>> lines;
    mutable std::optional<std::vector<Section>> sections;
    mutable std::optional<std::vector<ExtradataEntry>> extradata;
    mutable std::map<std::u8string, std::u8string, std::less<>> hikariValues;

    void changed() const
    {
        lines.reset();
        sections.reset();
        extradata.reset();
        hikariValues.clear();
    }

    bridge::DocumentCore &sealed() const
    {
        if (!core)
            seal();
        return **core;
    }

    template <typename Change>
    bool replaceLine(LineId id, Change &&change)
    {
        auto &doc = sealed();
        const std::size_t address = bridge::line_address(doc, id.value);
        if (!address)
            return false;
        auto copy = std::make_shared<LineRecord>(*lineAt(address));
        change(*copy);
        changed();
        return bridge::replace_line(doc, std::move(copy));
    }

    void seal() const
    {
        Staging plain = staging ? std::move(*staging) : Staging{};
        staging.reset();
        const auto &src = plain.source.bytes;
        core = bridge::new_document({reinterpret_cast<const std::uint8_t *>(src.data()), src.size()},
                                    plain.source.encoding == TextEncoding::Utf8WithBom ? 1 : 0,
                                    static_cast<std::uint8_t>(plain.format), plain.nextLineId);
        for (auto &section : plain.sections) {
            bridge::push_section(**core, static_cast<std::uint8_t>(section.kind), bytes(section.header),
                                 section.headerSpan.has_value(), spanOut(section.headerSpan.value_or(SourceSpan{})));
            for (auto &record : section.records)
                bridge::push_record(**core, recordIn(std::move(record)));
        }
        for (const auto &entry : plain.extradata)
            bridge::push_extradata(**core, entry.id, bytes(entry.data.key), bytes(entry.data.value));
        bridge::set_frame_rate(**core, frameRateIn(plain.frameRate));
        changed();
    }

    static bridge::RecordIn recordIn(Record record)
    {
        bridge::RecordIn in{};
        std::visit(
            [&](auto &r) {
                using T = std::decay_t<decltype(r)>;
                if constexpr (std::is_same_v<T, LineRecord>) {
                    in.kind = 0;
                    in.line = std::make_shared<LineRecord>(std::move(r));
                } else if constexpr (std::is_same_v<T, StyleRecord>) {
                    in.kind = 1;
                    in.span = spanOut(r.span);
                    in.name = owned(r.name);
                    in.fields = fieldsOut(r.fields);
                    in.edited = r.edited;
                    in.inserted = r.inserted;
                } else if constexpr (std::is_same_v<T, PropertyRecord>) {
                    in.kind = 2;
                    in.span = spanOut(r.span);
                    in.key = owned(r.key);
                    in.value = owned(r.value);
                    in.edited = r.edited;
                    in.inserted = r.inserted;
                } else if constexpr (std::is_same_v<T, FormatRecord>) {
                    in.kind = 3;
                    in.span = spanOut(r.span);
                    in.fields = fieldsOut(r.fields);
                } else {
                    in.kind = 4;
                    in.span = spanOut(r.span);
                    in.has_inserted_text = r.inserted.has_value();
                    if (r.inserted)
                        in.inserted_text = owned(*r.inserted);
                }
            },
            record);
        return in;
    }

    std::vector<Section> materialize() const
    {
        const auto &doc = sealed();
        std::vector<Section> out;
        for (std::size_t s = 0; s < bridge::section_count(doc); ++s) {
            const auto info = bridge::section_info(doc, s);
            Section section{static_cast<SectionKind>(info.kind), text(info.header),
                            info.has_header_span ? std::optional(spanIn(info.header_span)) : std::nullopt,
                            {}};
            section.records.reserve(info.record_count);
            for (std::size_t r = 0; r < info.record_count; ++r)
                section.records.push_back(recordOut(doc, s, r));
            out.push_back(std::move(section));
        }
        return out;
    }

    static Record recordOut(const bridge::DocumentCore &doc, std::size_t s, std::size_t r)
    {
        const auto info = bridge::record_info(doc, s, r);
        const auto fields = [&] {
            std::vector<std::u8string> out;
            for (std::size_t f = 0; f < info.field_count; ++f) {
                const auto field = bridge::record_field(doc, s, r, f);
                out.emplace_back(reinterpret_cast<const char8_t *>(field.data()), field.size());
            }
            return out;
        };
        switch (info.kind) {
        case 0: return *lineAt(info.line);
        case 1: return StyleRecord{text(info.name), fields(), spanIn(info.span), info.inserted, info.edited};
        case 2: return PropertyRecord{text(info.key), text(info.value), spanIn(info.span), info.edited, info.inserted};
        case 3: return FormatRecord{fields(), spanIn(info.span)};
        default:
            return OpaqueRecord{spanIn(info.span),
                                info.has_inserted_text ? std::optional(text(info.inserted_text)) : std::nullopt};
        }
    }

    Staging &unsealed()
    {
        if (staging)
            return *staging;
        Staging plain;
        if (core) {
            const auto &doc = **core;
            const auto src = bridge::source(doc);
            plain.source.bytes.resize(src.size());
            std::memcpy(plain.source.bytes.data(), src.data(), src.size());
            plain.source.encoding = bridge::encoding(doc) == 1 ? TextEncoding::Utf8WithBom : TextEncoding::Utf8;
            plain.sections = materialize();
            plain.nextLineId = bridge::next_line_id(doc);
            plain.format = static_cast<SubtitleFormat>(bridge::format(doc));
            for (const auto &e : bridge::extradata(doc))
                plain.extradata.push_back({e.id, {text(e.key), text(e.value)}});
            plain.frameRate = frameRateOut(bridge::frame_rate(doc));
            core.reset();
        }
        staging = std::move(plain);
        changed();
        return *staging;
    }
};

Document::Document() : m_impl(std::make_unique<Impl>()) {}

Document::~Document() = default;

Document::Document(const Document &other) : m_impl(std::make_unique<Impl>())
{
    *this = other;
}

Document &Document::operator=(const Document &other)
{
    if (this == &other)
        return *this;
    auto impl = std::make_unique<Impl>();
    if (other.m_impl->core)
        impl->core = bridge::clone_document(**other.m_impl->core);
    impl->staging = other.m_impl->staging;
    m_impl = std::move(impl);
    return *this;
}

Document::Document(Document &&other) noexcept : m_impl(std::move(other.m_impl))
{
    other.m_impl = std::make_unique<Impl>();
}

Document &Document::operator=(Document &&other) noexcept
{
    std::swap(m_impl, other.m_impl);
    return *this;
}

SourceView Document::source() const
{
    if (m_impl->staging)
        return SourceView{m_impl->staging->source.bytes, m_impl->staging->source.encoding};
    const auto &doc = m_impl->sealed();
    const auto src = bridge::source(doc);
    return SourceView{{reinterpret_cast<const std::byte *>(src.data()), src.size()},
                      bridge::encoding(doc) == 1 ? TextEncoding::Utf8WithBom : TextEncoding::Utf8};
}

const std::vector<Section> &Document::sections() const
{
    if (m_impl->staging)
        return m_impl->staging->sections;
    if (!m_impl->sections)
        m_impl->sections = m_impl->materialize();
    return *m_impl->sections;
}

std::vector<const LineRecord *> Document::lines() const
{
    counters::documentLinesCalls.fetch_add(1, std::memory_order_relaxed);
    if (m_impl->staging) {
        std::vector<const LineRecord *> out;
        for (const auto &section : m_impl->staging->sections)
            for (const auto &record : section.records)
                if (const auto *line = std::get_if<LineRecord>(&record))
                    out.push_back(line);
        return out;
    }
    if (!m_impl->lines) {
        const auto addresses = bridge::line_addresses(m_impl->sealed());
        m_impl->lines.emplace();
        m_impl->lines->reserve(addresses.size());
        for (const auto address : addresses)
            m_impl->lines->push_back(lineAt(address));
    }
    return *m_impl->lines;
}

const LineRecord *Document::line(LineId id) const
{
    const std::size_t address = bridge::line_address(m_impl->sealed(), id.value);
    return address ? lineAt(address) : nullptr;
}

std::optional<std::size_t> Document::row(LineId id) const
{
    const std::int64_t row = bridge::line_row(m_impl->sealed(), id.value);
    return row < 0 ? std::nullopt : std::optional(static_cast<std::size_t>(row));
}

std::uint64_t newChangeVersion()
{
    static std::atomic<std::uint64_t> next{1};
    return next.fetch_add(1, std::memory_order_relaxed);
}

bool Document::editLine(LineId id, const std::function<void(LineRecord &)> &change, ChangeMark mark)
{
    return m_impl->replaceLine(id, [&](LineRecord &line) {
        const std::uint64_t version = line.changeVersion;
        change(line);
        line.edited = true;
        if (mark != ChangeMark::Restored)
            line.changeVersion = mark == ChangeMark::Changed ? newChangeVersion() : version;
    });
}

bool Document::setLineText(LineId id, std::u8string text)
{
    return m_impl->replaceLine(id, [&](LineRecord &line) {
        line.text = std::move(text);
        line.edited = true;
        line.changeVersion = newChangeVersion();
    });
}

bool Document::setLineUnconfirmed(LineId id, bool unconfirmed)
{
    return m_impl->replaceLine(id, [&](LineRecord &line) {
        line.unconfirmed = unconfirmed;
        line.edited = true;
        line.changeVersion = newChangeVersion();
    });
}

bool Document::markLineChanged(LineId id)
{
    return m_impl->replaceLine(id, [](LineRecord &line) { line.changeVersion = newChangeVersion(); });
}

namespace {

std::optional<LineId> placed(std::uint64_t id)
{
    return id ? std::optional(LineId{id}) : std::nullopt;
}

std::shared_ptr<LineRecord> marked(LineRecord line, ChangeMark mark)
{
    if (mark == ChangeMark::Changed)
        line.changeVersion = newChangeVersion();
    return std::make_shared<LineRecord>(std::move(line));
}

}

std::optional<LineId> Document::insertLineAfter(LineId after, LineRecord line, ChangeMark mark)
{
    auto shared = marked(std::move(line), mark);
    m_impl->changed();
    return placed(bridge::insert_line_after(m_impl->sealed(), after.value, std::move(shared)));
}

std::optional<LineId> Document::insertLineBefore(LineId before, LineRecord line, ChangeMark mark)
{
    auto shared = marked(std::move(line), mark);
    m_impl->changed();
    return placed(bridge::insert_line_before(m_impl->sealed(), before.value, std::move(shared)));
}

std::optional<LineId> Document::appendLine(LineRecord line, ChangeMark mark)
{
    auto shared = marked(std::move(line), mark);
    m_impl->changed();
    return placed(bridge::append_line(m_impl->sealed(), std::move(shared)));
}

bool Document::removeLine(LineId id)
{
    m_impl->changed();
    return bridge::remove_line(m_impl->sealed(), id.value);
}

std::size_t Document::removeLinesIf(const std::function<bool(const LineRecord &)> &remove)
{
    std::vector<std::uint64_t> ids;
    for (const LineRecord *line : lines())
        if (remove(*line))
            ids.push_back(line->id.value);
    if (ids.empty())
        return 0;
    m_impl->changed();
    return bridge::remove_lines(m_impl->sealed(), {ids.data(), ids.size()});
}

bool Document::moveLine(LineId id, std::optional<LineId> before)
{
    m_impl->changed();
    return bridge::move_line(m_impl->sealed(), id.value, before ? before->value : 0);
}

std::size_t Document::editLines(const std::function<bool(LineRecord &)> &change)
{
    std::size_t edited = 0;
    for (const LineRecord *line : lines()) {
        auto copy = std::make_shared<LineRecord>(*line);
        const bool marked = change(*copy);
        if (marked) {
            copy->edited = true;
            copy->changeVersion = newChangeVersion();
            ++edited;
        } else if (*copy == *line) {
            continue;
        }
        bridge::replace_line(m_impl->sealed(), std::move(copy));
    }
    m_impl->changed();
    return edited;
}

bool Document::arrangeLines(std::vector<std::variant<LineId, LineRecord>> order)
{
    ::rust::Vec<bridge::ArrangeEntry> entries;
    for (auto &entry : order) {
        if (const auto *id = std::get_if<LineId>(&entry)) {
            entries.push_back(bridge::ArrangeEntry{id->value, nullptr});
            continue;
        }
        auto line = std::get<LineRecord>(std::move(entry));
        line.changeVersion = newChangeVersion();
        entries.push_back(bridge::ArrangeEntry{0, std::make_shared<LineRecord>(std::move(line))});
    }
    m_impl->changed();
    return bridge::arrange_lines(m_impl->sealed(), std::move(entries));
}

std::optional<std::u8string> Document::scriptInfo(std::u8string_view key) const
{
    return optionalText(bridge::script_info(m_impl->sealed(), bytes(key)));
}

bool Document::setScriptInfo(std::u8string_view key, std::u8string value)
{
    m_impl->changed();
    return bridge::set_script_info(m_impl->sealed(), bytes(key), bytes(value));
}

bool Document::removeScriptInfo(std::u8string_view key)
{
    m_impl->changed();
    return bridge::remove_script_info(m_impl->sealed(), bytes(key));
}

std::optional<std::u8string_view> Document::hikariProperty(std::u8string_view key) const
{
    if (const auto cached = m_impl->hikariValues.find(key); cached != m_impl->hikariValues.end())
        return std::u8string_view(cached->second);
    auto value = optionalText(bridge::hikari_property(m_impl->sealed(), bytes(key)));
    if (!value)
        return std::nullopt;
    return std::u8string_view(m_impl->hikariValues.emplace(std::u8string(key), std::move(*value)).first->second);
}

bool Document::setHikariProperty(std::u8string_view key, std::u8string value)
{
    m_impl->changed();
    return bridge::set_hikari_property(m_impl->sealed(), bytes(key), bytes(value));
}

std::optional<std::u8string> Document::projectGarbage(std::u8string_view key) const
{
    return optionalText(bridge::project_garbage(m_impl->sealed(), bytes(key)));
}

bool Document::setProjectGarbage(std::u8string_view key, std::u8string value)
{
    m_impl->changed();
    return bridge::set_project_garbage(m_impl->sealed(), bytes(key), bytes(value));
}

bool Document::removeProjectGarbage(std::u8string_view key)
{
    m_impl->changed();
    return bridge::remove_project_garbage(m_impl->sealed(), bytes(key));
}

bool Document::appendStyle(std::vector<std::u8string> fields)
{
    m_impl->changed();
    return bridge::append_style(m_impl->sealed(), fieldsOut(fields));
}

bool Document::removeStyle(std::u8string_view name)
{
    m_impl->changed();
    return bridge::remove_style(m_impl->sealed(), bytes(name));
}

bool Document::editStyle(std::size_t index, std::vector<std::u8string> fields)
{
    m_impl->changed();
    return bridge::edit_style(m_impl->sealed(), index, fieldsOut(fields));
}

bool Document::rearrangeStyles(const std::vector<StyleSlot> &slots)
{
    ::rust::Vec<bridge::StyleSlotIn> in;
    for (const auto &slot : slots)
        in.push_back(bridge::StyleSlotIn{slot.from ? static_cast<std::int64_t>(*slot.from) : -1, slot.fields.has_value(),
                                         slot.fields ? fieldsOut(*slot.fields) : ::rust::Vec<bridge::Bytes>{}});
    m_impl->changed();
    return bridge::rearrange_styles(m_impl->sealed(), std::move(in));
}

bool Document::rearrangeScriptInfo(const std::vector<PropertySlot> &slots)
{
    ::rust::Vec<bridge::PropertySlotIn> in;
    for (const auto &slot : slots)
        in.push_back(bridge::PropertySlotIn{slot.from ? static_cast<std::int64_t>(*slot.from) : -1,
                                            slot.property.has_value(),
                                            slot.property ? owned(slot.property->first) : ::rust::Vec<std::uint8_t>{},
                                            slot.property ? owned(slot.property->second) : ::rust::Vec<std::uint8_t>{}});
    m_impl->changed();
    return bridge::rearrange_script_info(m_impl->sealed(), std::move(in));
}

bool Document::addAttachment(AttachmentKind kind, std::u8string_view name, const std::vector<std::byte> &data)
{
    m_impl->changed();
    return bridge::add_attachment(m_impl->sealed(), kind == AttachmentKind::Graphic, bytes(name),
                                  {reinterpret_cast<const std::uint8_t *>(data.data()), data.size()});
}

bool Document::removeAttachment(std::size_t index)
{
    m_impl->changed();
    return bridge::remove_attachment(m_impl->sealed(), index);
}

const std::vector<ExtradataEntry> &Document::extradata() const
{
    if (m_impl->staging)
        return m_impl->staging->extradata;
    if (!m_impl->extradata) {
        m_impl->extradata.emplace();
        for (const auto &e : bridge::extradata(m_impl->sealed()))
            m_impl->extradata->push_back({e.id, {text(e.key), text(e.value)}});
    }
    return *m_impl->extradata;
}

SubtitleFormat Document::format() const
{
    if (m_impl->staging)
        return m_impl->staging->format;
    return static_cast<SubtitleFormat>(bridge::format(m_impl->sealed()));
}

const std::optional<FrameRate> &Document::frameRate() const
{
    if (m_impl->staging)
        return m_impl->staging->frameRate;
    m_impl->frameRate = frameRateOut(bridge::frame_rate(m_impl->sealed()));
    return m_impl->frameRate;
}

void Document::setFrameRate(FrameRate rate)
{
    auto &doc = m_impl->sealed();
    bridge::set_frame_rate(doc, frameRateIn(rate));
    for (const LineRecord *line : lines()) {
        if (!line->startFrame && !line->endFrame)
            continue;
        auto copy = std::make_shared<LineRecord>(*line);
        const auto resolve = [&](std::optional<std::int64_t> frame, TimeField &field) {
            if (!frame)
                return;
            const auto seconds = rate.secondsAt(VideoFrameIndex(*frame));
            if (!seconds)
                return;
            const auto us =
                mulDiv(seconds->numerator(), 1'000'000, seconds->denominator(), 1, Rounding::NearestTiesAway);
            if (us)
                field.value = DocumentTime(*us);
        };
        resolve(copy->startFrame, copy->start);
        resolve(copy->endFrame, copy->end);
        bridge::replace_line(doc, std::move(copy));
    }
    m_impl->changed();
}

Document DocumentCoreAccess::adopt(::rust::Box<bridge::DocumentCore> core)
{
    Document document;
    document.m_impl->core = std::move(core);
    return document;
}

const bridge::DocumentCore &DocumentCoreAccess::core(const Document &document)
{
    return document.m_impl->sealed();
}

::rust::Box<bridge::DocumentCore> DocumentCoreAccess::clone(const Document &document)
{
    return bridge::clone_document(document.m_impl->sealed());
}

::rust::Box<bridge::DocumentCore> DocumentCoreAccess::take(Document &&document)
{
    document.m_impl->sealed();
    auto core = std::move(*document.m_impl->core);
    document.m_impl->core.reset();
    document.m_impl->changed();
    return core;
}

void DocumentCoreAccess::dropCaches(const Document &document)
{
    document.m_impl->changed();
}

SourceText &DocumentBuilder::source(Document &d)
{
    return d.m_impl->unsealed().source;
}

std::vector<Section> &DocumentBuilder::sections(Document &d)
{
    return d.m_impl->unsealed().sections;
}

LineId DocumentBuilder::nextLineId(Document &d)
{
    return LineId{d.m_impl->unsealed().nextLineId++};
}

void DocumentBuilder::setFormat(Document &d, SubtitleFormat f)
{
    if (d.m_impl->staging)
        d.m_impl->staging->format = f;
    else
        bridge::set_format(d.m_impl->sealed(), static_cast<std::uint8_t>(f));
}

std::uint64_t DocumentBuilder::peekNextLineId(const Document &d)
{
    return d.m_impl->staging ? d.m_impl->staging->nextLineId : bridge::next_line_id(d.m_impl->sealed());
}

void DocumentBuilder::setNextLineId(Document &d, std::uint64_t next)
{
    d.m_impl->unsealed().nextLineId = next;
}

std::vector<ExtradataEntry> &DocumentBuilder::extradata(Document &d)
{
    return d.m_impl->unsealed().extradata;
}

}
