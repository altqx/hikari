#include "hikari/application/resample.h"

#include "hikari/application/grid_split.h"
#include "hikari/application/matrix_conversion.h"
#include "hikari/application/script_resolution.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"
#include "hikari/core/style.h"
#include "hikari/core/text_projection.h"

#include <algorithm>
#include <clocale>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <optional>
#include <set>
#include <string>
#include <vector>

namespace hikari::application {

namespace {

using u8 = std::u8string;
using u8v = std::u8string_view;

bool toCDouble(u8v text, double &out)
{
    if (text.empty())
        return false;
    char stack[64];
    std::string heap;
    const char *cstr = nullptr;
    if (text.size() < sizeof(stack)) {
        for (std::size_t i = 0; i < text.size(); ++i) {
            if (text[i] > 0x7F)
                return false;
            stack[i] = static_cast<char>(text[i]);
        }
        stack[text.size()] = '\0';
        cstr = stack;
    } else {
        heap.reserve(text.size());
        for (const char8_t c : text) {
            if (c > 0x7F)
                return false;
            heap += static_cast<char>(c);
        }
        cstr = heap.c_str();
    }
    char *end = nullptr;
    const double value = std::strtod(cstr, &end);
    if (end == cstr || *end != '\0')
        return false;
    out = value;
    return true;
}

int atoi8(const u8 &text)
{
    return std::atoi(reinterpret_cast<const char *>(text.c_str()));
}

u8 number(long long value)
{
    const std::string s = std::to_string(value);
    return u8(s.begin(), s.end());
}

void appendFloat(u8 &out, double value)
{
    char buf[64];
    const int n = std::snprintf(buf, sizeof buf, "%5.3f", static_cast<double>(static_cast<float>(value)));
    if (n <= 0)
        return;
    std::size_t len = static_cast<std::size_t>(n);
    std::size_t remove = 0;
    for (std::size_t i = len - 1; i > 0; --i) {
        if (buf[i] == '0')
            ++remove;
        else if (buf[i] == '.') {
            ++remove;
            break;
        } else {
            break;
        }
    }
    len -= remove;
    std::size_t first = 0;
    while (first < len && buf[first] == ' ')
        ++first;
    out.append(reinterpret_cast<const char8_t *>(buf + first), len - first);
}

u8 getfloat8(double value)
{
    u8 out;
    appendFloat(out, value);
    return out;
}

bool isDigit(char8_t c)
{
    return c >= u8'0' && c <= u8'9';
}

u8v trimmed(u8v s)
{
    const auto b = s.find_first_not_of(u8" \t\r\n");
    if (b == u8v::npos)
        return {};
    const auto e = s.find_last_not_of(u8" \t\r\n");
    return s.substr(b, e - b + 1);
}

u8v matchResampleTag(u8v tag)
{
    if (tag.size() < 2)
        return {};
    switch (tag[0]) {
    case u8'p':
        if (tag.size() > 3 && tag.starts_with(u8"pos"))
            return u8"pos";
        return u8"p";
    case u8'm':
        return tag.size() > 4 && tag.starts_with(u8"move") ? u8v(u8"move") : u8v{};
    case u8'b':
        return tag.size() > 4 && tag.starts_with(u8"bord") ? u8v(u8"bord") : u8v{};
    case u8's':
        return tag.size() > 4 && tag.starts_with(u8"shad") ? u8v(u8"shad") : u8v{};
    case u8'o':
        return tag.size() > 3 && tag.starts_with(u8"org") ? u8v(u8"org") : u8v{};
    case u8'f':
        if (tag.size() > 4 && tag.starts_with(u8"fscx"))
            return u8"fscx";
        if (tag.size() > 4 && tag.starts_with(u8"fscy"))
            return u8"fscy";
        if (tag.size() > 3 && tag.starts_with(u8"fsp"))
            return u8"fsp";
        if (tag.size() > 2 && tag.starts_with(u8"fs"))
            return u8"fs";
        return {};
    case u8'c':
        return tag.size() > 4 && tag.starts_with(u8"clip") ? u8v(u8"clip") : u8v{};
    case u8'i':
        return tag.size() > 5 && tag.starts_with(u8"iclip") ? u8v(u8"iclip") : u8v{};
    case u8'x':
        if (tag.size() > 5 && tag.starts_with(u8"xbord"))
            return u8"xbord";
        if (tag.size() > 5 && tag.starts_with(u8"xshad"))
            return u8"xshad";
        return {};
    case u8'y':
        if (tag.size() > 5 && tag.starts_with(u8"ybord"))
            return u8"ybord";
        if (tag.size() > 5 && tag.starts_with(u8"yshad"))
            return u8"yshad";
        return {};
    default: return {};
    }
}

struct TagData {
    u8v name;
    std::size_t start = 0;
    std::size_t len = 0;
    bool multiValue = false;
};

void parseTags(u8v txt, std::vector<TagData> &out)
{
    out.clear();
    const std::size_t len = txt.size();
    std::size_t pos = 0, plainStart = 0;
    bool tagsBlock = false, drawing = false;
    if (len < 1)
        return;
    while (pos < len) {
        const char8_t ch = txt[pos];
        if (ch == u8'}') {
            tagsBlock = false;
            plainStart = pos + 1;
        } else if (ch == u8'{' || pos >= len - 1) {
            tagsBlock = true;
            if (pos >= len - 1)
                ++pos;
            if (drawing && plainStart + 1 <= pos)
                out.push_back({u8"pvector", plainStart, pos - plainStart, false});
        } else if (tagsBlock && ch == u8'\\') {
            ++pos;
            const std::size_t slash = txt.find(u8'\\', pos), bracket = txt.find(u8'}', pos);
            const std::size_t tagEnd = slash == u8v::npos && bracket == u8v::npos ? len
                                       : slash == u8v::npos                       ? bracket
                                       : bracket == u8v::npos                     ? slash
                                                                                  : std::min(slash, bracket);
            u8v tag = txt.substr(pos, tagEnd - pos);
            if (!tag.empty() && tag.back() == u8')')
                tag.remove_suffix(1);
            if (const u8v name = matchResampleTag(tag); !name.empty()) {
                const char8_t first = tag[name.size()];
                if (first == u8'(' || isDigit(first) || first == u8'.' || first == u8'-' || first == u8'+') {
                    const u8v value = tag.substr(name.size());
                    if (name == u8"p") {
                        drawing = trimmed(value) != u8"0";
                    } else if (first == u8'(') {
                        const u8v inner = value.substr(1);
                        const auto close = inner.find(u8')');
                        out.push_back(
                            {name, pos + name.size() + 1, close == u8v::npos ? inner.size() : close, true});
                    } else {
                        std::size_t valLen = value.size();
                        double ignored = 0;
                        if (!toCDouble(value, ignored)) {
                            valLen = 0;
                            while (valLen < value.size()) {
                                const char8_t c = value[valLen];
                                if (!isDigit(c) && c != u8'.' && c != u8'-' && c != u8'+')
                                    break;
                                ++valLen;
                            }
                        }
                        out.push_back({name, pos + name.size(), valLen, false});
                    }
                    pos = tagEnd - 1;
                }
            }
        }
        ++pos;
    }
}

void splitTokens(u8v text, char8_t delim, std::vector<u8v> &out)
{
    out.clear();
    for (std::size_t i = 0; i < text.size();) {
        const auto j = std::min(text.find(delim, i), text.size());
        if (j > i)
            out.push_back(text.substr(i, j - i));
        i = j + 1;
    }
}

}

Resolution scriptResolution(const core::Document &document)
{
    return playersScriptResolution(writtenScriptResolution(document));
}

bool sameShape(Resolution subs, Resolution video)
{
    if (subs.width < 1 || subs.height < 1 || video.width < 1 || video.height < 1)
        return true;
    const double x = double(video.width) / subs.width, y = double(video.height) / subs.height;
    return std::abs(x / y - 1) < .01;
}

Edges fittingEdges(Resolution from, Resolution to, bool crop)
{
    if (from.width < 1 || from.height < 1 || to.width < 1 || to.height < 1)
        return {};
    const double fromAspect = double(from.width) / from.height, toAspect = double(to.width) / to.height;
    if (std::abs(fromAspect - toAspect) / toAspect <= .01)
        return {};
    const std::int64_t crossed = std::int64_t(from.height) * to.width - std::int64_t(from.width) * to.height;
    Edges edges;
    if ((toAspect > fromAspect) != crop)
        edges.left = edges.right = static_cast<int>(crossed / (2 * std::int64_t(to.height)));
    else
        edges.top = edges.bottom = static_cast<int>(-crossed / (2 * std::int64_t(to.width)));
    return edges;
}

void resizeSubtitles(core::Document &document, float xnsize, float ynsize, bool stretch, const ResampleWarning &warn,
                     Edges edges)
{
    const float val = std::min(xnsize, ynsize), val1 = std::max(xnsize, ynsize);
    const float stretched = stretch ? val1 / val : 1.f;
    const bool taller = ynsize > xnsize;
    const float valFscx = taller ? 1.f : stretched, valFscy = taller ? stretched : 1.f;
    const float vectorXScale = xnsize / valFscx, vectorYScale = ynsize / valFscy;

    const auto styles = core::decodeStyles(document);
    for (std::size_t i = 0; i < styles.size(); ++i) {
        core::StyleValues s = styles[i];
        s.marginLeft = number(static_cast<int>((atoi8(s.marginLeft) + edges.left) * xnsize));
        s.marginRight = number(static_cast<int>((atoi8(s.marginRight) + edges.right) * xnsize));
        s.marginVertical = number(static_cast<int>((atoi8(s.marginVertical) + edges.top) * ynsize));
        const auto stretchScale = [](u8 &field, float by) {
            if (by == 1.f)
                return;
            double scale = 100;
            toCDouble(field, scale);
            field = getfloat8(scale * by);
        };
        stretchScale(s.scaleX, valFscx);
        stretchScale(s.scaleY, valFscy);
        double fs = 0;
        if (!toCDouble(s.fontsize, fs))
            fs = atoi8(s.fontsize);
        fs *= val;
        s.fontsize = getfloat8(fs);
        double ol = 0;
        toCDouble(s.outlineWidth, ol);
        s.outlineWidth = getfloat8(ol * val);
        double sh = 0;
        toCDouble(s.shadow, sh);
        s.shadow = getfloat8(sh * val);
        double fsp = 0;
        toCDouble(s.spacing, fsp);
        s.spacing = getfloat8(fsp * val);
        document.editStyle(i, core::legacy::styleRawFields(s));
    }

    bool anyCandidate = false;
    for (const auto *line : document.lines()) {
        if (line->comment)
            continue;
        if (line->marginLeft.value || line->marginRight.value || line->marginVertical.value) {
            anyCandidate = true;
            break;
        }
        const u8 &raw = line->translation.empty() ? line->text : line->translation;
        if (raw.find(u8'{') != u8::npos) {
            anyCandidate = true;
            break;
        }
    }
    if (!anyCandidate)
        return;

    std::vector<TagData> tags;
    std::vector<u8v> tokBuf;
    struct Replacement {
        std::size_t start;
        std::size_t len;
        u8 text;
    };
    std::vector<Replacement> replacements;
    u8 rebuilt;
    int row = 0;
    document.editLines([&](core::LineRecord &line) {
        ++row;
        if (line.comment)
            return false;
        bool marginChanged = false;
        auto scaleMargin = [&](core::IntField &field, int shift, float scale) {
            const int v = static_cast<int>(field.value);
            if (!v)
                return;
            field.value = static_cast<int>((v + shift) * scale);
            field.lexeme = number(field.value);
            marginChanged = true;
        };
        scaleMargin(line.marginLeft, edges.left, xnsize);
        scaleMargin(line.marginRight, edges.right, xnsize);
        scaleMargin(line.marginVertical, edges.top, ynsize);

        u8 &target = line.translation.empty() ? line.text : line.translation;
        if (target.find(u8'{') == u8::npos)
            return marginChanged;

        parseTags(target, tags);
        if (tags.empty())
            return marginChanged;

        auto log = [&](u8v value, u8v tag) {
            if (warn)
                warn(row, core::toUtf16(value), core::toUtf16(tag));
        };
        replacements.clear();
        for (auto it = tags.rbegin(); it != tags.rend(); ++it) {
            const TagData &tag = *it;
            if (tag.name == u8"fscy" && valFscy == 1.f)
                continue;
            const u8v tagValue = u8v(target).substr(tag.start, tag.len);
            u8 resized;
            double value = 0;
            const bool clipLike = tag.name.ends_with(u8"clip") || tag.name == u8"pvector";
            if (clipLike && tagValue.find(u8'm') != u8v::npos) {
                const auto mPos = tagValue.find(u8'm');
                resized.append(tagValue.substr(0, mPos));
                resized.append(u8"m ");
                const bool drawing = tag.name == u8"pvector";
                const float xscale = drawing ? vectorXScale : xnsize, yscale = drawing ? vectorYScale : ynsize;
                const int xshift = drawing ? 0 : edges.left, yshift = drawing ? 0 : edges.top;
                int ii = 0;
                splitTokens(tagValue.substr(mPos + 1), u8' ', tokBuf);
                for (u8v tkn : tokBuf) {
                    if (tkn != u8"m" && tkn != u8"l" && tkn != u8"b" && tkn != u8"s" && tkn != u8"c") {
                        const bool hasC = tkn.ends_with(u8'c');
                        if (hasC)
                            tkn.remove_suffix(1);
                        if (toCDouble(tkn, value)) {
                            value = (ii % 2 == 0) ? (value + xshift) * xscale : (value + yshift) * yscale;
                            appendFloat(resized, value);
                        } else {
                            log(tkn, tag.name);
                            resized.append(tkn);
                        }
                        if (hasC)
                            resized.push_back(u8'c');
                        resized.push_back(u8' ');
                        ++ii;
                    } else {
                        resized.append(tkn);
                        resized.push_back(u8' ');
                    }
                }
                while (!resized.empty() && (resized.back() == u8' ' || resized.back() == u8'\t'))
                    resized.pop_back();
            } else if (tag.multiValue) {
                int ii = 0;
                splitTokens(tagValue, u8',', tokBuf);
                for (u8v rawTkn : tokBuf) {
                    const u8v tkn = trimmed(rawTkn);
                    if (ii < 4 && toCDouble(tkn, value)) {
                        value = (ii % 2 == 0) ? (value + edges.left) * xnsize : (value + edges.top) * ynsize;
                        appendFloat(resized, value);
                    } else {
                        if (ii < 4)
                            log(tkn, tag.name);
                        resized.append(tkn);
                    }
                    resized.push_back(u8',');
                    ++ii;
                }
                if (!resized.empty())
                    resized.pop_back();
            } else {
                if (toCDouble(tagValue, value)) {
                    value *= tag.name == u8"fscx"         ? valFscx
                             : tag.name == u8"fscy"       ? valFscy
                             : tag.name == u8"fs"         ? val1
                             : tag.name.starts_with(u8'x') ? xnsize
                             : tag.name.starts_with(u8'y') ? ynsize
                                                           : val;
                    appendFloat(resized, value);
                } else {
                    log(tagValue, tag.name);
                    resized.assign(tagValue);
                }
            }
            replacements.push_back({tag.start, tag.len, std::move(resized)});
        }
        if (replacements.empty())
            return marginChanged;

        rebuilt.clear();
        rebuilt.reserve(target.size() + 16);
        std::size_t pos = 0;
        for (auto it = replacements.rbegin(); it != replacements.rend(); ++it) {
            rebuilt.append(target, pos, it->start - pos);
            rebuilt.append(it->text);
            pos = it->start + it->len;
        }
        rebuilt.append(target, pos, target.size() - pos);
        target = rebuilt;
        return true;
    });
}

namespace {

namespace persp = visual::perspective;

int infoNumber(const core::Document &d, std::u8string_view key)
{
    const auto v = d.scriptInfo(key);
    return v ? atoi8(*v) : 0;
}

struct Rotation {
    double rx = 1, ry = 1, z0 = 0, z1 = 0;
    bool stretch = false;
    double shiftX = 0, shiftY = 0;

    bool anamorphic() const { return rx != ry; }
    bool reaches(const persp::LineState &s) const
    {
        const persp::Transform &t = s.transform;
        if (t.frx != 0 || t.fry != 0)
            return anamorphic() || std::abs(z1 - z0 * ry) > 1e-9 * z1;
        const bool turned = std::remainder(t.frz, 360.) != 0;
        if (!anamorphic())
            return false;
        return stretch ? turned || t.fax != 0 || t.fay != 0 : turned && s.ownOrg;
    }
};

struct Turned {
    core::LineId id;
    int row = 0;
    persp::LineState before;
};

persp::Reader readerOf(const core::Document &d, Resolution r, const persp::TextMeasure &measure)
{
    persp::Reader out;
    out.document = &d;
    out.width = r.width;
    out.height = r.height;
    out.measure = measure;
    return out;
}

std::vector<Turned> turnedLines(const core::Document &d, Resolution from, const Rotation &rotation,
                                const ResampleOptions &options)
{
    const persp::Reader reader = readerOf(d, from, options.measure);
    persp::StyleCache styles;
    std::vector<Turned> out;
    int row = 0;
    for (const auto *line : d.lines()) {
        ++row;
        if (line->comment)
            continue;
        const persp::LineState tags = persp::readTags(reader, *line, styles);
        if (!rotation.reaches(tags))
            continue;
        const auto read = tags.hasMove ? std::nullopt : persp::readLine(reader, *line, styles);
        if (read)
            out.push_back({line->id, row, *read});
        else if (options.unadjusted)
            options.unadjusted(row);
    }
    return out;
}

std::optional<persp::Transform> keptShape(const persp::LineState &before, const persp::LineState &after,
                                          const Rotation &rotation)
{
    double dx = rotation.rx, dy = rotation.ry;
    if (rotation.anamorphic() && !rotation.stretch) {
        const double w0 = before.box.width() * before.transform.fscx;
        const double h0 = before.box.layoutHeight() * before.transform.fscy;
        if (!(w0 > 0) || !(h0 > 0))
            return std::nullopt;
        dx = after.box.width() * after.transform.fscx / w0;
        dy = after.box.layoutHeight() * after.transform.fscy / h0;
    }
    const visual::PointF c0 = persp::shownPosition(before.transform, rotation.z0);
    const auto map = [&](visual::PointF p) {
        return visual::PointF{static_cast<float>((c0.x + rotation.shiftX) * rotation.rx + dx * (p.x - c0.x)),
                              static_cast<float>((c0.y + rotation.shiftY) * rotation.ry + dy * (p.y - c0.y))};
    };
    persp::Quad quad = persp::textToQuad(before.transform, before.box, rotation.z0);
    for (visual::PointF &p : quad)
        p = map(p);
    persp::Transform from = after.transform;
    from.org = map(before.transform.org);
    from.bord = {static_cast<float>(before.transform.bord.x * dx), static_cast<float>(before.transform.bord.y * dy)};
    from.shad = {static_cast<float>(before.transform.shad.x * dx), static_cast<float>(before.transform.shad.y * dy)};
    return persp::quadToTransform(quad, after.box, persp::OrgMode::Keep, from, rotation.z1);
}

void keepShapes(core::Document &d, Resolution to, const std::vector<Turned> &turned, const Rotation &rotation,
                const ResampleOptions &options)
{
    if (turned.empty())
        return;
    const persp::Reader reader = readerOf(d, to, options.measure);
    persp::StyleCache styles;
    for (const Turned &line : turned) {
        const core::LineRecord *now = d.line(line.id);
        const auto after = now ? persp::readLine(reader, *now, styles) : std::nullopt;
        const auto t = after ? keptShape(line.before, *after, rotation) : std::nullopt;
        if (!t) {
            if (options.unadjusted)
                options.unadjusted(line.row);
            continue;
        }
        const u8 text = core::toUtf8(persp::writeTransform(reader, styles, *now, *t));
        d.editLine(line.id, [&](core::LineRecord &l) { (l.translation.empty() ? l.text : l.translation) = text; });
    }
}

}

std::expected<void, CommandRefusal> changeResolution(EditSession &session, Resolution from, Resolution to,
                                                     bool resample, const ResampleOptions &options)
{
    const auto &document = session.document();
    const auto format = document.format();
    if (format != core::SubtitleFormat::Ass && format != core::SubtitleFormat::PlainText)
        return std::unexpected(CommandRefusal::Invalid);
    std::optional<MatrixConversion> conversion;
    if (resample && !options.matrix.empty()) {
        const auto written = document.scriptInfo(u8"YCbCr Matrix");
        conversion = written ? MatrixConversion::between(std::string(written->begin(), written->end()), options.matrix)
                             : std::nullopt;
        if (!conversion)
            return std::unexpected(CommandRefusal::Invalid);
    }
    const Edges edges = resample ? options.edges : Edges{};
    const Resolution edged{from.width + edges.left + edges.right, from.height + edges.top + edges.bottom};
    if (edged.width < 1 || edged.height < 1)
        return std::unexpected(CommandRefusal::Invalid);
    std::set<core::LineId> touches;
    for (const auto *line : document.lines())
        touches.emplace_hint(touches.end(), line->id);
    return session.run(Command{"Changing subtitles resolution", session.revision(), touches, [&](core::Document &d) {
        const int layoutX = infoNumber(d, u8"LayoutResX"), layoutY = infoNumber(d, u8"LayoutResY");
        const bool layout = layoutX > 0 && layoutY > 0;
        const int newLayoutY =
            layout ? layoutY + static_cast<int>(std::lround(layoutY * double(edges.top + edges.bottom) / from.height))
                   : 0;
        const auto layoutHeight = [&](int scriptHeight, int layoutValue) {
            return layout ? layoutValue : options.frameHeight > 0 ? options.frameHeight : scriptHeight;
        };
        const Rotation rotation{to.width / static_cast<double>(edged.width),
                                to.height / static_cast<double>(edged.height),
                                persp::screenZ(edged.height, layoutHeight(edged.height, layoutY)),
                                persp::screenZ(to.height, layoutHeight(to.height, newLayoutY)),
                                options.stretch,
                                double(edges.left),
                                double(edges.top)};
        const auto turned =
            resample && options.adjustRotations ? turnedLines(d, from, rotation, options) : std::vector<Turned>{};

        const auto setLayout = [&] {
            if (options.layout) {
                d.setScriptInfo(u8"LayoutResX", number(options.layout->width));
                d.setScriptInfo(u8"LayoutResY", number(options.layout->height));
            }
            return true;
        };
        d.setScriptInfo(u8"PlayResX", number(to.width));
        d.setScriptInfo(u8"PlayResY", number(to.height));
        if (!resample)
            return setLayout();
        if (layout) {
            const double aspectChange = (to.width / static_cast<double>(to.height)) /
                                        (from.width / static_cast<double>(from.height));
            d.setScriptInfo(u8"LayoutResX", number(std::llround(layoutX * (double(newLayoutY) / layoutY) * aspectChange)));
            d.setScriptInfo(u8"LayoutResY", number(newLayoutY));
        }
        resizeSubtitles(d, to.width / static_cast<float>(edged.width), to.height / static_cast<float>(edged.height),
                        options.stretch, options.unscaled, edges);
        keepShapes(d, to, turned, rotation, options);
        if (conversion) {
            convertColours(d, *conversion);
            d.setScriptInfo(u8"YCbCr Matrix", u8(options.matrix.begin(), options.matrix.end()));
        }
        return setLayout();
    }});
}


namespace {

u8 plainText(std::u8string_view text)
{
    u8 out;
    for (const char8_t c : text)
        if (c != u8'{' && c != u8'}' && c != u8'\n' && c != u8'\r' && c != u8'\\')
            out += c;
    return out;
}

u8 rectangle(long long x0, long long y0, long long x1, long long y1)
{
    return u8"m " + number(x0) + u8" " + number(y0) + u8" l " + number(x1) + u8" " + number(y0) + u8" " + number(x1) +
           u8" " + number(y1) + u8" " + number(x0) + u8" " + number(y1) + u8" ";
}

u8 dashedBox(double left, double top, double right, double bottom, Resolution canvas)
{
    const long long dash = std::max(4LL, std::llround(canvas.width * .012)),
                    thick = std::max(2LL, std::llround(canvas.height / 360.0));
    const long long l = std::llround(left), t = std::llround(top), r = std::llround(right), b = std::llround(bottom);
    u8 shape;
    for (long long x = l; x < r; x += 2 * dash) {
        const long long end = std::min(x + dash, r);
        shape += rectangle(x, t, end, t + thick) + rectangle(x, b - thick, end, b);
    }
    for (long long y = t; y < b; y += 2 * dash) {
        const long long end = std::min(y + dash, b);
        shape += rectangle(l, y, l + thick, end) + rectangle(r - thick, y, r, end);
    }
    return u8"Dialogue: 2,0:00:00.00,0:00:10.00,Sign,,0,0,0,,{\\an7\\pos(0,0)\\bord0\\shad0\\1c&HFFFFFF&\\p1}" + shape +
           u8"\r\n";
}

}

std::vector<std::byte> resolutionPreviewScript(Resolution subs, Resolution video, ResolutionChoice choice,
                                               std::u8string_view line, std::u8string_view sign)
{
    if (subs.width < 1 || subs.height < 1 || video.width < 1 || video.height < 1)
        return {};
    const long long w = subs.width, h = subs.height;
    const long long boxLeft = std::llround(w * .6), boxTop = std::llround(h * .14), boxWidth = std::llround(w * .28),
                    boxHeight = std::llround(h * .12);
    const u8 style = u8",Arial,";
    const u8 script =
        u8"[Script Info]\r\nScriptType: v4.00+\r\nWrapStyle: 2\r\nScaledBorderAndShadow: Yes\r\nPlayResX: " + number(w) +
        u8"\r\nPlayResY: " + number(h) +
        u8"\r\n\r\n[V4+ Styles]\r\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
        u8"BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, "
        u8"Alignment, MarginL, MarginR, MarginV, Encoding\r\nStyle: Default" + style + number(std::llround(h * .065)) +
        u8",&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1," + number(std::max(1LL, std::llround(h / 360.0))) +
        u8",0,2,10,10," + number(std::llround(h * .05)) + u8",1\r\nStyle: Sign" + style + number(std::llround(h * .05)) +
        u8",&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,0,0,5,0,0,0,1\r\n\r\n[Events]\r\n"
        u8"Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n"
        u8"Dialogue: 0,0:00:00.00,0:00:10.00,Sign,,0,0,0,,{\\an7\\pos(" + number(boxLeft) + u8"," + number(boxTop) +
        u8")\\1c&H327D2E&\\p1}" + rectangle(0, 0, boxWidth, boxHeight) +
        u8"\r\nDialogue: 1,0:00:00.00,0:00:10.00,Sign,,0,0,0,,{\\an5\\pos(" + number(boxLeft + boxWidth / 2) + u8"," +
        number(boxTop + boxHeight / 2) + u8")}" + plainText(sign) +
        u8"\r\nDialogue: 0,0:00:00.00,0:00:10.00,Default,,0,0,0,," + plainText(line) + u8"\r\n";
    const bool resample = choice == ResolutionChoice::Resample || choice == ResolutionChoice::Stretch;
    const bool sizeOnly = choice == ResolutionChoice::SizeOnly;
    if (!resample && !sizeOnly)
        return {reinterpret_cast<const std::byte *>(script.data()), reinterpret_cast<const std::byte *>(script.data()) + script.size()};
    const u8 full = sizeOnly ? script + dashedBox(double(boxLeft) * video.width / w, double(boxTop) * video.height / h,
                                                  double(boxLeft + boxWidth) * video.width / w,
                                                  double(boxTop + boxHeight) * video.height / h, video)
                             : script;
    auto loaded = core::loadAss({reinterpret_cast<const std::byte *>(full.data()), full.size()});
    auto &document = loaded.document;
    if (resample)
        resizeSubtitles(document, video.width / static_cast<float>(w), video.height / static_cast<float>(h),
                        choice == ResolutionChoice::Stretch);
    document.setScriptInfo(u8"PlayResX", number(video.width));
    document.setScriptInfo(u8"PlayResY", number(video.height));
    return core::encodeAss(document);
}

}
