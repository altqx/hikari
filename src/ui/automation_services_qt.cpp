#include "automation_services_qt.h"

#include <QClipboard>
#include <QDir>
#include <QFont>
#include <QFontInfo>
#include <QFontMetrics>
#include <QGuiApplication>
#include <QImage>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#endif

#include <absl/container/flat_hash_map.h>

#include <algorithm>
#include <atomic>
#include <bit>
#include <compare>
#include <cstdint>
#include <cstdlib>
#include <list>
#include <map>
#include <mutex>
#include <string_view>
#include <tuple>

namespace hikari::ui {

namespace {

std::string field(const std::vector<std::string> &style, std::size_t i)
{
    return i < style.size() ? style[i] : std::string();
}

double number(const std::vector<std::string> &style, std::size_t i)
{
    return std::atof(field(style, i).c_str());
}

bool flag(const std::vector<std::string> &style, std::size_t i)
{
    return std::atoi(field(style, i).c_str()) != 0;
}

#ifdef _WIN32
constexpr std::size_t kMaxGdiFonts = 64;

std::atomic<unsigned> g_gdiFontsChanged{0};

std::shared_ptr<void> addToGdi(const std::vector<std::byte> &bytes)
{
    DWORD faces = 0;
    HANDLE handle = AddFontMemResourceEx(const_cast<std::byte *>(bytes.data()), static_cast<DWORD>(bytes.size()),
                                         nullptr, &faces);
    if (!handle)
        return nullptr;
    return std::shared_ptr<void>(handle, [](void *h) { RemoveFontMemResourceEx(h); });
}
#else
constexpr std::size_t kMaxQtFonts = 64;
#endif

constexpr std::size_t kMaxMeasureEntries = 16384;

std::atomic<std::uint64_t> g_shapedCalls{0};

// ASS v4+ style field positions.
enum : std::size_t { Fontname = 1, Fontsize = 2, Bold = 7, Italic = 8, Underline = 9, StrikeOut = 10, ScaleX = 11,
                     ScaleY = 12, Spacing = 13, Encoding = 22 };

QString qs(const std::string &s)
{
    return QString::fromUtf8(s.data(), static_cast<qsizetype>(s.size()));
}

struct FontStamp {
    std::uint64_t reloads = 0;
    unsigned gdi = 0;
    bool operator==(const FontStamp &) const = default;
};

FontStamp currentFontStamp()
{
#ifdef _WIN32
    return {application::subtitleFontsReloads(), g_gdiFontsChanged.load(std::memory_order_relaxed)};
#else
    return {application::subtitleFontsReloads(), 0};
#endif
}

struct StyleSpec {
    std::string fontname;
    float fontsize = 0;
    float spacing = 0;
    float scalex = 1;
    float scaley = 1;
    bool bold = false;
    bool italic = false;
    bool underline = false;
    bool strikeOut = false;
    int encoding = 0;
};

StyleSpec parseStyle(const std::vector<std::string> &style)
{
    StyleSpec spec;
    spec.fontname = field(style, Fontname);
    spec.fontsize = static_cast<float>(number(style, Fontsize)) * 64.f;
    spec.spacing = static_cast<float>(number(style, Spacing)) * 64.f;
    spec.scalex = static_cast<float>(number(style, ScaleX)) / 100.f;
    spec.scaley = static_cast<float>(number(style, ScaleY)) / 100.f;
    spec.bold = flag(style, Bold);
    spec.italic = flag(style, Italic);
    spec.underline = flag(style, Underline);
    spec.strikeOut = flag(style, StrikeOut);
    spec.encoding = std::atoi(field(style, Encoding).c_str());
    return spec;
}

struct RawExtents {
    float width = 0, height = 0, descent = 0, externalLeading = 0;
};

application::TextExtents scaledExtents(const StyleSpec &spec, const RawExtents &raw)
{
    return application::TextExtents{spec.scalex * (raw.width / 64.f), spec.scaley * (raw.height / 64.f),
                                    spec.scaley * (raw.descent / 64.f), spec.scaley * (raw.externalLeading / 64.f)};
}

struct MeasureKey {
    std::string fontname;
    std::uint32_t fontsizeBits = 0;
    std::uint32_t spacingBits = 0;
    int encoding = 0;
    std::uint8_t flags = 0;
    std::string text;
    bool operator==(const MeasureKey &) const = default;
};

MeasureKey makeMeasureKey(const StyleSpec &spec, const std::string &text)
{
    const std::uint8_t flags = static_cast<std::uint8_t>((spec.bold ? 1 : 0) | (spec.italic ? 2 : 0) |
                                                         (spec.underline ? 4 : 0) | (spec.strikeOut ? 8 : 0));
    return {spec.fontname, std::bit_cast<std::uint32_t>(spec.fontsize), std::bit_cast<std::uint32_t>(spec.spacing),
            spec.encoding, flags, text};
}

struct MeasureKeyHash {
    static std::size_t combine(std::size_t seed, std::size_t value)
    {
        return seed ^ (value + 0x9e3779b97f4a7c15ULL + (seed << 6) + (seed >> 2));
    }
    std::size_t operator()(const MeasureKey &k) const noexcept
    {
        std::size_t h = std::hash<std::string>{}(k.fontname);
        h = combine(h, std::hash<std::uint32_t>{}(k.fontsizeBits));
        h = combine(h, std::hash<std::uint32_t>{}(k.spacingBits));
        h = combine(h, std::hash<int>{}(k.encoding));
        h = combine(h, std::hash<std::uint8_t>{}(k.flags));
        h = combine(h, std::hash<std::string>{}(k.text));
        return h;
    }
};

struct SharedMeasureCache {
    using Entry = std::pair<MeasureKey, std::optional<RawExtents>>;
    std::mutex mutex;
    FontStamp stamp;
    std::list<Entry> lru;
    absl::flat_hash_map<MeasureKey, std::list<Entry>::iterator, MeasureKeyHash> index;

    void syncStampLocked(FontStamp current)
    {
        if (stamp == current)
            return;
        index.clear();
        lru.clear();
        stamp = current;
    }

    bool lookupLocked(const MeasureKey &key, std::optional<RawExtents> &out)
    {
        const auto found = index.find(key);
        if (found == index.end())
            return false;
        lru.splice(lru.begin(), lru, found->second);
        out = found->second->second;
        return true;
    }

    void insertLocked(MeasureKey key, std::optional<RawExtents> value)
    {
        if (const auto found = index.find(key); found != index.end()) {
            found->second->second = value;
            lru.splice(lru.begin(), lru, found->second);
            return;
        }
        while (lru.size() >= kMaxMeasureEntries) {
            index.erase(lru.back().first);
            lru.pop_back();
        }
        lru.emplace_front(std::move(key), value);
        index.emplace(lru.front().first, lru.begin());
    }
};

SharedMeasureCache &sharedCache()
{
    static SharedMeasureCache cache;
    return cache;
}

}

std::string QtClipboardPort::text() const
{
    const QClipboard *clipboard = QGuiApplication::clipboard();
    return clipboard ? clipboard->text().toStdString() : std::string();
}

bool QtClipboardPort::setText(const std::string &text)
{
    QClipboard *clipboard = QGuiApplication::clipboard();
    if (!clipboard)
        return false;
    clipboard->setText(qs(text));
    return true;
}

void GdiFontLeases::hold(const std::vector<application::FontLease> &fonts)
{
#ifdef _WIN32
    decltype(m_held) held;
    bool changed = false;
    for (const application::FontLease &font : fonts) {
        if (!font.bytes || font.bytes->empty() ||
            std::ranges::find(held, font.bytes, &decltype(held)::value_type::first) != held.end())
            continue;
        const auto kept = std::ranges::find(m_held, font.bytes, &decltype(held)::value_type::first);
        if (kept != m_held.end()) {
            held.push_back(*kept);
        } else if (auto handle = addToGdi(*font.bytes)) {
            held.emplace_back(font.bytes, std::move(handle));
            changed = true;
        }
    }
    changed = changed || held.size() != m_held.size();
    m_held = std::move(held);
    if (changed)
        ++g_gdiFontsChanged;
#else
    (void)fonts;
#endif
}

struct QtTextMeasurePort::Cache {
    std::mutex mutex;
    FontStamp stamp;
#ifdef _WIN32
    struct GdiFont {
        void *handle = nullptr;
        long descent = 0, externalLeading = 0;
    };
    void *dc = nullptr;
    void *dcFont = nullptr;
    std::map<std::tuple<std::wstring, long, long, int, int, int, int>, GdiFont> fonts;

    ~Cache()
    {
        dropFonts();
        if (dc)
            DeleteDC(static_cast<HDC>(dc));
    }

    void dropFonts()
    {
        if (dc && dcFont)
            SelectObject(static_cast<HDC>(dc), static_cast<HGDIOBJ>(dcFont));
        for (const auto &[key, font] : fonts)
            DeleteObject(static_cast<HFONT>(font.handle));
        fonts.clear();
    }

    const GdiFont *selectFontLocked(const StyleSpec &spec)
    {
        if (!dc) {
            dc = CreateCompatibleDC(nullptr);
            if (!dc)
                return nullptr;
            SetMapMode(static_cast<HDC>(dc), MM_TEXT);
        }
        HDC hdc = static_cast<HDC>(dc);
        LOGFONTW lf{};
        lf.lfHeight = static_cast<LONG>(spec.fontsize);
        lf.lfWeight = spec.bold ? FW_BOLD : FW_NORMAL;
        lf.lfItalic = spec.italic;
        lf.lfUnderline = spec.underline;
        lf.lfStrikeOut = spec.strikeOut;
        lf.lfCharSet = static_cast<BYTE>(spec.encoding);
        lf.lfOutPrecision = OUT_TT_PRECIS;
        lf.lfClipPrecision = CLIP_DEFAULT_PRECIS;
        lf.lfQuality = ANTIALIASED_QUALITY;
        lf.lfPitchAndFamily = DEFAULT_PITCH | FF_DONTCARE;
        const std::wstring face = qs(spec.fontname).toStdWString();
        wcsncpy_s(lf.lfFaceName, face.c_str(), _TRUNCATE);
        const auto key = std::tuple{std::wstring(lf.lfFaceName), static_cast<long>(lf.lfHeight),
                                    static_cast<long>(lf.lfWeight), static_cast<int>(lf.lfItalic),
                                    static_cast<int>(lf.lfUnderline), static_cast<int>(lf.lfStrikeOut),
                                    static_cast<int>(lf.lfCharSet)};
        auto found = fonts.find(key);
        if (found == fonts.end()) {
            if (fonts.size() >= kMaxGdiFonts)
                dropFonts();
            HFONT font = CreateFontIndirectW(&lf);
            if (!font)
                return nullptr;
            HGDIOBJ previous = SelectObject(hdc, font);
            if (!dcFont)
                dcFont = previous;
            TEXTMETRICW tm{};
            GetTextMetricsW(hdc, &tm);
            found = fonts.emplace(key, GdiFont{font, tm.tmDescent, tm.tmExternalLeading}).first;
        } else {
            SelectObject(hdc, static_cast<HFONT>(found->second.handle));
        }
        return &found->second;
    }

    std::optional<RawExtents> measureOneLocked(const StyleSpec &spec, const GdiFont &font, const std::string &text)
    {
        const QString string = qs(text);
        if (string.isEmpty())
            return RawExtents{};
        g_shapedCalls.fetch_add(1, std::memory_order_relaxed);
        const std::wstring wide = string.toStdWString();
        HDC hdc = static_cast<HDC>(dc);
        RawExtents raw{};
        SIZE sz{};
        if (spec.spacing != 0) {
            for (const wchar_t c : wide) {
                GetTextExtentPoint32W(hdc, &c, 1, &sz);
                raw.width += static_cast<float>(sz.cx) + spec.spacing;
                raw.height = static_cast<float>(sz.cy);
            }
        } else {
            GetTextExtentPoint32W(hdc, wide.c_str(), static_cast<int>(wide.size()), &sz);
            raw.width = static_cast<float>(sz.cx);
            raw.height = static_cast<float>(sz.cy);
        }
        raw.descent = static_cast<float>(font.descent);
        raw.externalLeading = static_cast<float>(font.externalLeading);
        return raw;
    }
#else
    struct QtFontKey {
        std::string fontname;
        bool bold = false;
        bool italic = false;
        bool underline = false;
        bool strikeOut = false;
        int pixelHeight = 1;
        auto operator<=>(const QtFontKey &) const = default;
    };
    QImage device;
    std::map<std::tuple<std::string, std::string, bool, bool, int>, int> points;
    std::map<QtFontKey, QFontMetrics> fonts;

    void dropFonts()
    {
        fonts.clear();
        points.clear();
    }

    const QFontMetrics &metricsForLocked(const StyleSpec &spec)
    {
        if (device.isNull()) {
            device = QImage(1, 1, QImage::Format_ARGB32);
            device.setDotsPerMeterX(3780);
            device.setDotsPerMeterY(3780);
        }
        // The style's size is the line's height, as GDI's positive lfHeight makes it on Windows, not the em.
        const int pixelHeight = std::max(1, static_cast<int>((spec.fontsize / 64.f) + 0.5f));
        const QtFontKey fontKey{spec.fontname, spec.bold, spec.italic, spec.underline, spec.strikeOut, pixelHeight};
        if (const auto existing = fonts.find(fontKey); existing != fonts.end())
            return existing->second;
        if (fonts.size() >= kMaxQtFonts)
            fonts.clear();
        QFont font(qs(spec.fontname));
        font.setBold(spec.bold);
        font.setItalic(spec.italic);
        font.setUnderline(spec.underline);
        font.setStrikeOut(spec.strikeOut);
        const auto heightAt = [&](int pt) {
            font.setPointSize(pt);
            return QFontMetrics(font, &device).height();
        };
        const QFontInfo face(font);
        const auto key = std::tuple{face.family().toStdString(), face.styleName().toStdString(), font.bold(),
                                    font.italic(), pixelHeight};
        auto found = points.find(key);
        if (found == points.end()) {
            int pt = std::max(1, pixelHeight * 3 / 4);
            pt = std::max(1, static_cast<int>(pt * static_cast<double>(pixelHeight) / heightAt(pt)));
            while (pt > 1 && heightAt(pt) > pixelHeight)
                --pt;
            while (heightAt(pt + 1) <= pixelHeight)
                ++pt;
            found = points.emplace(key, pt).first;
        }
        font.setPointSize(found->second);
        return fonts.emplace(fontKey, QFontMetrics(font, &device)).first->second;
    }

    RawExtents measureOneLocked(const StyleSpec &spec, const QFontMetrics &metrics, const std::string &text)
    {
        const QString string = qs(text);
        if (string.isEmpty())
            return RawExtents{};
        g_shapedCalls.fetch_add(1, std::memory_order_relaxed);
        RawExtents raw{};
        if (spec.spacing != 0) {
            for (const QChar c : string) {
                raw.width += static_cast<float>(metrics.horizontalAdvance(c)) * 64.f + spec.spacing;
                raw.height = static_cast<float>(metrics.height()) * 64.f;
            }
        } else {
            raw.width = static_cast<float>(metrics.horizontalAdvance(string)) * 64.f;
            raw.height = static_cast<float>(metrics.height()) * 64.f;
        }
        raw.descent = static_cast<float>(metrics.descent()) * 64.f;
        raw.externalLeading = static_cast<float>(metrics.leading()) * 64.f;
        return raw;
    }
#endif

    void syncStampLocked(FontStamp current)
    {
        if (stamp == current)
            return;
        dropFonts();
        stamp = current;
    }
};

QtTextMeasurePort::QtTextMeasurePort() : m_cache(std::make_unique<Cache>()) {}
QtTextMeasurePort::~QtTextMeasurePort() = default;

std::uint64_t QtTextMeasurePort::shapedCalls()
{
    return g_shapedCalls.load(std::memory_order_relaxed);
}

void QtTextMeasurePort::clearSharedCache()
{
    auto &shared = sharedCache();
    const std::scoped_lock lock(shared.mutex);
    shared.index.clear();
    shared.lru.clear();
}

std::optional<application::TextExtents> QtTextMeasurePort::measure(const std::vector<std::string> &style,
                                                                   const std::string &text)
{
    if (text.empty())
        return application::TextExtents{};
    const StyleSpec spec = parseStyle(style);
    const FontStamp stamp = currentFontStamp();
    MeasureKey key = makeMeasureKey(spec, text);
    {
        auto &shared = sharedCache();
        const std::scoped_lock lock(shared.mutex);
        shared.syncStampLocked(stamp);
        std::optional<RawExtents> cached;
        if (shared.lookupLocked(key, cached))
            return cached ? std::optional(scaledExtents(spec, *cached)) : std::nullopt;
    }
    std::optional<RawExtents> measured;
    {
        const std::scoped_lock lock(m_cache->mutex);
        m_cache->syncStampLocked(stamp);
#ifdef _WIN32
        if (const auto *font = m_cache->selectFontLocked(spec))
            measured = m_cache->measureOneLocked(spec, *font, text);
#else
        const QFontMetrics &metrics = m_cache->metricsForLocked(spec);
        measured = m_cache->measureOneLocked(spec, metrics, text);
#endif
    }
    {
        auto &shared = sharedCache();
        const std::scoped_lock lock(shared.mutex);
        shared.syncStampLocked(currentFontStamp());
        if (shared.stamp == stamp)
            shared.insertLocked(std::move(key), measured);
    }
    return measured ? std::optional(scaledExtents(spec, *measured)) : std::nullopt;
}

std::vector<std::optional<application::TextExtents>> QtTextMeasurePort::measureMany(
    const std::vector<std::string> &style, const std::vector<std::string> &texts)
{
    std::vector<std::optional<application::TextExtents>> out(texts.size());
    if (texts.empty())
        return out;
    const StyleSpec spec = parseStyle(style);
    const FontStamp stamp = currentFontStamp();
    std::vector<std::size_t> missPositions;
    std::vector<std::size_t> missUnique;
    std::vector<MeasureKey> uniqueMissKeys;
    absl::flat_hash_map<std::string_view, std::size_t> seenMiss;
    {
        auto &shared = sharedCache();
        const std::scoped_lock lock(shared.mutex);
        shared.syncStampLocked(stamp);
        for (std::size_t i = 0; i < texts.size(); ++i) {
            if (texts[i].empty()) {
                out[i] = application::TextExtents{};
                continue;
            }
            MeasureKey key = makeMeasureKey(spec, texts[i]);
            std::optional<RawExtents> cached;
            if (shared.lookupLocked(key, cached)) {
                if (cached)
                    out[i] = scaledExtents(spec, *cached);
            } else {
                const auto [it, inserted] = seenMiss.emplace(texts[i], uniqueMissKeys.size());
                if (inserted)
                    uniqueMissKeys.push_back(std::move(key));
                missPositions.push_back(i);
                missUnique.push_back(it->second);
            }
        }
    }
    if (uniqueMissKeys.empty())
        return out;
    std::vector<std::optional<RawExtents>> measured(uniqueMissKeys.size());
    {
        const std::scoped_lock lock(m_cache->mutex);
        m_cache->syncStampLocked(stamp);
#ifdef _WIN32
        if (const auto *font = m_cache->selectFontLocked(spec))
            for (std::size_t u = 0; u < uniqueMissKeys.size(); ++u)
                measured[u] = m_cache->measureOneLocked(spec, *font, uniqueMissKeys[u].text);
#else
        const QFontMetrics &metrics = m_cache->metricsForLocked(spec);
        for (std::size_t u = 0; u < uniqueMissKeys.size(); ++u)
            measured[u] = m_cache->measureOneLocked(spec, metrics, uniqueMissKeys[u].text);
#endif
    }
    for (std::size_t k = 0; k < missPositions.size(); ++k)
        if (const auto &raw = measured[missUnique[k]])
            out[missPositions[k]] = scaledExtents(spec, *raw);
    {
        auto &shared = sharedCache();
        const std::scoped_lock lock(shared.mutex);
        shared.syncStampLocked(currentFontStamp());
        if (shared.stamp == stamp)
            for (std::size_t u = 0; u < uniqueMissKeys.size(); ++u)
                shared.insertLocked(std::move(uniqueMissKeys[u]), measured[u]);
    }
    return out;
}

QStringList nameFiltersOf(const std::string &wildcard)
{
    const QStringList parts = qs(wildcard).split(QLatin1Char('|'));
    QStringList filters;
    for (qsizetype i = 0; i + 1 < parts.size(); i += 2) {
        QString label = parts[i].trimmed();
        // A script's wx label often repeats its patterns: "Text files (*.txt)".
        if (label.endsWith(QLatin1Char(')')) && label.contains(QLatin1Char('(')))
            label = label.left(label.lastIndexOf(QLatin1Char('('))).trimmed();
        QStringList patterns = parts[i + 1].split(QLatin1Char(';'), Qt::SkipEmptyParts);
        for (QString &p : patterns)
            p = p.trimmed();
        filters << QStringLiteral("%1 (%2)").arg(label, patterns.join(QLatin1Char(' ')));
    }
    return filters;
}

AutomationFilePickerController::AutomationFilePickerController(QObject *parent) : QObject(parent) {}

void AutomationFilePickerController::pick(const application::FilePickerRequest &request,
                                std::function<void(std::optional<std::vector<std::string>>)> reply)
{
    if (m_reply)
        m_reply(std::nullopt);
    m_request = request;
    m_reply = std::move(reply);
    m_title = qs(request.title);
    m_folder = request.dir.empty() ? QUrl() : QUrl::fromLocalFile(qs(request.dir));
    m_file = request.file.empty() ? QUrl()
                                  : QUrl::fromLocalFile(QDir(qs(request.dir)).absoluteFilePath(qs(request.file)));
    m_filters = nameFiltersOf(request.wildcard);
    emit changed();
}

void AutomationFilePickerController::withdraw()
{
    if (!m_reply)
        return;
    m_reply = nullptr;
    emit changed();
}

void AutomationFilePickerController::accept(const QList<QUrl> &files)
{
    if (!m_reply)
        return;
    auto reply = std::move(m_reply);
    m_reply = nullptr;
    std::vector<std::string> paths;
    for (const QUrl &url : files)
        paths.push_back(QDir::toNativeSeparators(url.toLocalFile()).toStdString());
    emit changed();
    reply(paths.empty() ? std::nullopt : std::optional(std::move(paths)));
}

void AutomationFilePickerController::reject()
{
    if (!m_reply)
        return;
    auto reply = std::move(m_reply);
    m_reply = nullptr;
    emit changed();
    reply(std::nullopt);
}

}
