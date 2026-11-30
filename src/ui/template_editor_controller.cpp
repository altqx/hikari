#include "template_editor_controller.h"

#include "hikari/application/karaoke_presets.h"
#include "hikari/application/karaoke_templates.h"
#include "hikari/application/macro_transaction.h"
#include "hikari/application/node_graph.h"
#include "hikari/application/plugin_content.h"
#include "hikari/core/ass_save.h"
#include "hikari/core/editor_syntax.h"

#include <QCoreApplication>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPointer>
#include <QRegularExpression>

#include <algorithm>
#include <span>

namespace hikari::ui {

namespace {

// Lua's first line without its chunk name: `[string "…"]:3: attempt…` gives 3 and "attempt…", with no full stop.
std::pair<int, QString> luaMessage(const QString &message)
{
    QString first = message.section(QLatin1Char('\n'), 0, 0).trimmed();
    static const QRegularExpression chunk(QStringLiteral(R"(\[string ".*?"\]:(\d+): )"));
    int line = 0;
    for (auto m = chunk.match(first); m.hasMatch(); m = chunk.match(first)) {
        line = m.captured(1).toInt();
        first = first.mid(m.capturedEnd()).trimmed();
    }
    if (first.endsWith(QLatin1Char('.')) || first.endsWith(QChar(0x3002)))
        first.chop(1);
    return {line, first};
}

QVariantList charRange(const QString &text, int byteStart, int byteLength)
{
    const QByteArray bytes = text.toUtf8();
    if (byteStart - 1 + byteLength > bytes.size())
        return {};
    const int start = static_cast<int>(QString::fromUtf8(bytes.left(byteStart - 1)).size());
    const int length = static_cast<int>(QString::fromUtf8(bytes.mid(byteStart - 1, byteLength)).size());
    return {start, start + length};
}

QString qs(const std::u8string &s)
{
    return QString::fromUtf8(reinterpret_cast<const char *>(s.data()), static_cast<qsizetype>(s.size()));
}

std::u8string u8(const QString &s)
{
    const QByteArray b = s.toUtf8();
    return std::u8string(b.begin(), b.end());
}

QString translated(const char *text)
{
    return QCoreApplication::translate("HikariSub.TemplateEditor", text);
}

struct PresetEntry {
    const char *file, *title, *description;
    bool karaOK = false;
};
constexpr PresetEntry kPresets[] = {
    {"01-classic-fill.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Classic fill"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "The karaoke fills from left to right, fading in with the line and out after it.")},
    {"02-staggered-fade.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Staggered fade"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "Syllables fade in one after another, light up as they are sung and fade out together.")},
    {"03-colour-sweep.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Colour sweep"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "A second colour wipes across each syllable from left to right while it is sung.")},
    {"04-scale-pop.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Scale pop"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "Each syllable swells as it is sung and settles back to its style’s size in the sung colour.")},
    {"05-bounce.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Bounce"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Each syllable hops up and lands again while it is sung.")},
    {"06-glow.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Glow"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "A soft halo flares behind each syllable as it is sung, then fades.")},
    {"07-sparkles.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Sparkles"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Small sparks scatter from each syllable as it is sung.")},
    {"08-echo.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Echo"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "A copy of each syllable grows and fades away as it is sung.")},
    {"09-falling-letters.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Falling letters"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "Letters drop into place one by one, then light up syllable by syllable.")},
    {"10-palette.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Colour per line"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "Lines take turns through a short palette of fill colours, by their place in the file.")},
    {"11-word-pop.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Word pop"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Each word swells as it starts and settles back while it is sung."), true},
    {"12-word-wipe.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Word wipe"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "The line shows whole, and a second colour wipes across each word while it is sung."),
     true},
    {"13-letter-cascade.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Letter cascade"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Letters appear one after another along the line before it is sung."),
     true},
    {"14-letter-shimmer.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Letter shimmer"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Each letter tilts and brightens as it is sung, then straightens."),
     true},
    {"15-furigana-rise.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Furigana rise"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Furigana rises into place over each syllable as it is sung."), true},
    {"16-early-lead-in.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Early lead-in"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Each syllable lights up a moment before it is sung."), true},
    {"17-wave-bounce.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Wave bounce"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "Each syllable bobs up and down on a sine wave while it is sung (ln.kara)."),
     true},
    {"18-shape-burst.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Shape burst"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Six stars burst out of each syllable as it is sung (ln.kara)."), true},
    {"19-line-gradient.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Line gradient"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "The line’s letters run through a band of colours from left to right (ln.kara)."),
     true},
    {"20-thai-fade.ass", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Thai fade"),
     QT_TRANSLATE_NOOP("HikariSub.TemplateEditor",
                       "Each character cluster fades in as it is sung, so Thai vowels and tone marks stay on their letters."),
     true},
};

QString withoutTags(const std::u8string &text)
{
    QString out;
    int depth = 0;
    for (const QChar c : qs(text)) {
        if (c == QLatin1Char('{'))
            ++depth;
        else if (c == QLatin1Char('}') && depth > 0)
            --depth;
        else if (depth == 0)
            out += c;
    }
    return out.replace(QLatin1String("\\N"), QLatin1String(" ")).simplified();
}

std::int64_t msOf(const core::TimeField &t)
{
    return t.value.microseconds() / 1000;
}

QJsonObject reportOf(const std::string &report)
{
    const QJsonObject o = QJsonDocument::fromJson(QByteArray::fromStdString(report)).object();
    return o.value(QLatin1String("report")).toString() == QLatin1String("karaoke-templater") ? o : QJsonObject{};
}

struct Variable {
    const char *name;
    const char *help;
};

const std::vector<Variable> &variables()
{
    //: Template variables' descriptions in the template editor's list (karaoke templater docs)
    static const std::vector<Variable> list = {
        {"sstart", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "syllable start, from the line’s start (ms)")},
        {"send", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "syllable end, from the line’s start (ms)")},
        {"smid", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "middle of the syllable, from the line’s start (ms)")},
        {"sdur", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "syllable duration (ms)")},
        {"skdur", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "syllable duration in centiseconds")},
        {"si", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "number of the syllable in the line, from 1 (0: the text before the first \\k)")},
        {"sleft", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "x of the syllable’s left edge (px)")},
        {"scenter", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "x of the syllable’s centre (px)")},
        {"sright", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "x of the syllable’s right edge (px)")},
        {"swidth", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "width of the syllable (px)")},
        {"stop", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "y of the syllable’s top (px)")},
        {"smiddle", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "y of the syllable’s middle (px)")},
        {"sbottom", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "y of the syllable’s bottom (px)")},
        {"sheight", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "height of the syllable (px)")},
        {"sx", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "syllable position for \\pos, by alignment")},
        {"sy", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "syllable position for \\pos, by alignment")},
        {"layer", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the line’s layer")},
        {"lstart", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Line start, from the video’s start (ms)")},
        {"lend", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Line end, from the video’s start (ms)")},
        {"ldur", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Line duration (ms)")},
        {"lmid", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "middle of the line, from the video’s start (ms)")},
        {"style", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the line’s style")},
        {"actor", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the line’s actor")},
        {"margin_l", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "left margin")},
        {"margin_r", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "right margin")},
        {"margin_v", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "vertical margin")},
        {"margin_t", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "top margin")},
        {"margin_b", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "bottom margin")},
        {"syln", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "number of syllables in the line")},
        {"li", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "index of the line in the file, the Script Info and Style entries before it counted")},
        {"lleft", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "x of the line’s left edge (px)")},
        {"lcenter", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "x of the line’s centre (px)")},
        {"lright", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "x of the line’s right edge (px)")},
        {"lwidth", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "width of the line (px)")},
        {"ltop", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "y of the line’s top (px)")},
        {"lmiddle", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "y of the line’s middle (px)")},
        {"lbottom", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "y of the line’s bottom (px)")},
        {"lheight", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "height of the line (px)")},
        {"lx", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Line position for \\pos, by alignment")},
        {"ly", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Line position for \\pos, by alignment")},
        {"start", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sstart; lstart in a pre-line template")},
        {"end", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "send; lend in a pre-line template")},
        {"dur", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sdur; ldur in a pre-line template (ms)")},
        {"kdur", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "skdur; the line’s duration in centiseconds in a pre-line template")},
        {"mid", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "smid, from the line’s start; lmid, from the video’s start, in a pre-line template (ms)")},
        {"i", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "si; li in a pre-line template")},
        {"left", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sleft; lleft in a pre-line template")},
        {"center", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "scenter; lcenter in a pre-line template")},
        {"right", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sright; lright in a pre-line template")},
        {"width", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "swidth; lwidth in a pre-line template")},
        {"top", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "stop; ltop in a pre-line template")},
        {"middle", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "smiddle; lmiddle in a pre-line template")},
        {"bottom", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sbottom; lbottom in a pre-line template")},
        {"height", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sheight; lheight in a pre-line template")},
        {"x", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sx; lx in a pre-line template")},
        {"y", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sy; ly in a pre-line template")},
    };
    return list;
}

struct Function {
    const char *name;
    const char *insert;
    const char *help;
};

const std::vector<Function> &functions()
{
    static const std::vector<Function> list = {
        {"retime", "retime(\"syl\", 0, 0)",
         QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sets the generated line’s time, by mode")},
        {"relayer", "relayer(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sets the generated line’s layer")},
        {"restyle", "restyle(\"\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sets the generated line’s style")},
        {"maxloop", "maxloop(2)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "runs the template this many times")},
        {"loopctl", "loopctl(1, 2)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sets the loop’s counter and count")},
        {"remember", "remember(\"name\", 0)",
         QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "keeps a value for recall, and gives it")},
        {"remember_if", "remember_if(\"name\", 0, true)",
         QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "keeps a value when the condition holds")},
        {"recall", "recall.name", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a value kept by remember")},
        {"j", "j", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the loop’s counter, from 1")},
        {"maxj", "maxj", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the loop’s count")},
        {"line", "line.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the line being generated")},
        {"orgline", "orgline.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the karaoke line")},
        {"syl", "syl.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the syllable")},
        {"basesyl", "basesyl.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the syllable a furigana part is on")},
        {"meta", "meta.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the script’s resolution and properties")},
        {"math", "math.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Lua’s math library")},
        {"string", "string.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "Lua’s string library")},
        {"_G", "_G.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "every global, karaskel’s included")},
    };
    return list;
}

constexpr char kValueSeparator = '\x1e';

struct LnMember {
    const char *parent;
    const char *name;
    const char *insert;
    const char *help;
};

const std::vector<LnMember> &lnMembers()
{
    static const std::vector<LnMember> list = {
        {"ln", "init", "init(tenv)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "binds ln.kara to the template environment and adds its shorthands")},
        {"ln", "syltime", "syltime(0.5)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the unit’s start plus this share of its duration (ms)")},
        {"ln", "syldur", "syldur(0.5)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "this share of the unit’s duration, all of it with no argument (ms)")},
        {"ln", "randomize", "randomize(\"name\", 0, 10)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sets a template variable to a random whole number, once")},
        {"ln", "line", "line.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "tags and sizes of the karaoke line")},
        {"ln", "syl", "syl.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "tags and sizes of the current unit")},
        {"ln", "tag", "tag.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "builds \\pos, \\move and \\t tags")},
        {"ln", "wave", "wave.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "periodic animation as \\t steps")},
        {"ln", "color", "color.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "colours from RGB or HSL")},
        {"ln", "math", "math.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "rounding, ranges and interpolation")},
        {"ln", "shapes", "shapes.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "drawings for \\p1")},
        {"ln", "debug", "debug.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the progress bar")},
        {"ln.line", "tag", "tag(\"blur\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the first of each named tag in the karaoke line")},
        {"ln.line", "tags", "tags(\"t\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "every one of each named tag in the karaoke line")},
        {"ln.line", "c", "c(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the karaoke line’s colour N, or its style’s")},
        {"ln.line", "a", "a(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the karaoke line’s alpha N, or its style’s")},
        {"ln.line", "style_c", "style_c(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the style’s colour N")},
        {"ln.line", "style_a", "style_a(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the style’s alpha N")},
        {"ln.line", "buffers", "buffers(300, 300)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "lead-in and lead-out, from \\fad or empty end syllables (ms)")},
        {"ln.line", "len_stripped", "len_stripped()", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "characters in the karaoke line without tags")},
        {"ln.line", "len", "len()", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "characters in the karaoke line’s text")},
        {"ln.line", "len_raw", "len_raw()", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "characters in the karaoke line as written")},
        {"ln.syl", "tag", "tag(\"blur\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the first of each named tag in the unit")},
        {"ln.syl", "tags", "tags(\"t\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "every one of each named tag in the unit")},
        {"ln.syl", "c", "c(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the unit’s colour N, or its style’s")},
        {"ln.syl", "a", "a(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the unit’s alpha N, or its style’s")},
        {"ln.syl", "len_stripped", "len_stripped()", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "characters in the unit without tags")},
        {"ln.syl", "len", "len()", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "characters in the unit’s text")},
        {"ln.tag", "pos", "pos(5)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "\\an and \\pos at the unit’s anchor")},
        {"ln.tag", "move", "move(0, 0, 0, 0)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "\\an and \\move from offsets to the unit’s anchor")},
        {"ln.tag", "kanjipos", "kanjipos()", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "vertical placement for kanji, in karaOK mode")},
        {"ln.tag", "t", "t(0, 100, \"\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "\\t with whole-millisecond times")},
        {"ln.tag", "parse_transform", "parse_transform(\"\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "reads a \\t into a table")},
        {"ln.tag", "mod_transform", "mod_transform(\"\", \"+0\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "changes a \\t’s times or tags")},
        {"ln.tag", "parse_move", "parse_move(\"\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "reads a \\move into a table")},
        {"ln.wave", "new", "new(\"sine\", 1000, 10)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a wave: sine, square, triangle, sawtooth or noise")},
        {"ln.wave", "transform", "transform(w, \"frz\")", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "\\t steps that follow a wave")},
        {"ln.color", "byRGB", "byRGB(255, 255, 255)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a colour from red, green and blue (0–255)")},
        {"ln.color", "byHSL", "byHSL(0, 255, 128)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a colour from hue, saturation and lightness (0–255)")},
        {"ln.color", "lumaHSL", "lumaHSL(0, 255, 128)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a colour from hue, saturation and luma (0–255)")},
        {"ln.color", "rgb", "rgb.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "reads or adds to a colour’s red, green and blue")},
        {"ln.color", "hsl", "hsl.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "reads or adds to a colour’s hue, saturation and lightness")},
        {"ln.math", "clamp", "clamp(n, 0, 1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "n kept between min and max")},
        {"ln.math", "modloop", "modloop(n, 0, 360)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "n wrapped into a range")},
        {"ln.math", "modbounce", "modbounce(n, 0, 1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "n bounced back and forth in a range")},
        {"ln.math", "log", "log(10, n)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the logarithm of n to a base")},
        {"ln.math", "sgn", "sgn(n)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "-1 for a negative n, else 1")},
        {"ln.math", "round", "round(n, 2)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "n rounded to this many decimals")},
        {"ln.math", "round_fast", "round_fast(n)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "n rounded to a whole number")},
        {"ln.math", "random", "random(0, 1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a random number, to 4 decimals")},
        {"ln.math", "lerp", "lerp(0.5, 0, 1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "between two numbers, colours or alphas")},
        {"ln.math", "xerp", "xerp(0.5, 0, 1, 2)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "between two values, with acceleration")},
        {"ln.shapes", "shift", "shift(\"\", 0, 0)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a drawing moved by x and y")},
        {"ln.shapes", "rectangle", "rectangle(20, 10)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a rectangle drawing")},
        {"ln.shapes", "roundedRectangle", "roundedRectangle(20, 10, 3)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a rectangle drawing with round corners")},
        {"ln.shapes", "circle", "circle(10)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a circle drawing")},
        {"ln.shapes", "triangle", "triangle(10)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "an equilateral triangle drawing")},
        {"ln.shapes", "polygon", "polygon(6, 10)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a regular polygon drawing")},
        {"ln.shapes", "gear", "gear(10, 15, 20, 8, 0.5, 0.5, 0.5)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a gear drawing")},
        {"ln.shapes", "star", "star", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a ready-made drawing")},
        {"ln.shapes", "heart", "heart", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a ready-made drawing")},
        {"ln.shapes", "twinkle1", "twinkle1", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a ready-made drawing")},
        {"ln.shapes", "twinkle2", "twinkle2", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a ready-made drawing")},
        {"ln.shapes", "twinkle3", "twinkle3", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a ready-made drawing")},
        {"ln.shapes", "snowflake", "snowflake", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a ready-made drawing")},
        {"ln.shapes", "stolengleam", "stolengleam", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a ready-made drawing")},
        {"ln.debug", "prog", "prog(0.5)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sets the progress bar (0–1)")},
    };
    return list;
}

const std::vector<Function> &lnShorthands()
{
    static const std::vector<Function> list = {
        {"st", "st(0.5)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the unit’s start plus this share of its duration (ms)")},
        {"sd", "sd(0.5)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "this share of the unit’s duration, all of it with no argument (ms)")},
        {"gc", "gc(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the karaoke line’s colour N, or its style’s")},
        {"ga", "ga(1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "the karaoke line’s alpha N, or its style’s")},
        {"rgb", "rgb(255, 255, 255)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a colour from red, green and blue (0–255)")},
        {"hsl", "hsl(0, 255, 128)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a colour from hue, saturation and lightness (0–255)")},
        {"hsy", "hsy(0, 255, 128)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a colour from hue, saturation and luma (0–255)")},
        {"rnd", "rnd(0, 1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "a random number, to 4 decimals")},
        {"set", "set(\"name\", 0)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sets a template variable")},
        {"rset", "rset(\"name\", 0, 10)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "sets a template variable to a random whole number, once")},
        {"clamp", "clamp(n, 0, 1)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "n kept between min and max")},
        {"fl", "fl(n)", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "n rounded down")},
    };
    return list;
}

const Function kLn = {"ln", "ln.", QT_TRANSLATE_NOOP("HikariSub.TemplateEditor", "karaOK’s ln.kara library")};

QString qualifierBefore(const QString &text, int from)
{
    int at = from;
    while (at > 0 && text[at - 1] == QLatin1Char('.')) {
        int start = at - 1;
        while (start > 0 && (text[start - 1].isLetterOrNumber() || text[start - 1] == QLatin1Char('_')))
            --start;
        if (start == at - 1)
            break;
        at = start;
    }
    return at == from ? QString() : text.mid(at, from - 1 - at);
}

const QStringList &templateClasses()
{
    static const QStringList list = {QStringLiteral("pre-line"), QStringLiteral("line"), QStringLiteral("syl"),
                                     QStringLiteral("char"), QStringLiteral("furi")};
    return list;
}

const QStringList &codeClasses()
{
    static const QStringList list = {QStringLiteral("once"), QStringLiteral("line"), QStringLiteral("syl"),
                                     QStringLiteral("furi")};
    return list;
}

bool takesArgument(const QString &word)
{
    const QString w = word.toLower();
    return w == QLatin1String("loop") || w == QLatin1String("repeat") || w == QLatin1String("fx") ||
           w == QLatin1String("fxgroup");
}

// The templater reads `repeat` as `loop`.
bool sameModifier(const QString &a, const QString &b)
{
    const auto word = [](const QString &w) {
        return w.compare(QLatin1String("repeat"), Qt::CaseInsensitive) == 0 ? QStringLiteral("loop") : w.toLower();
    };
    return word(a) == word(b);
}

const QStringList &modifierWords()
{
    static const QStringList list = {QStringLiteral("all"),     QStringLiteral("repeat"),   QStringLiteral("loop"),
                                     QStringLiteral("notext"),  QStringLiteral("keeptags"), QStringLiteral("noblank"),
                                     QStringLiteral("multi"),   QStringLiteral("fx"),       QStringLiteral("fxgroup")};
    return list;
}

struct EffectWords {
    QString kind;
    QStringList classWords;
    QStringList otherClasses;
    QStringList modifiers;
};

EffectWords splitEffect(const QString &effect)
{
    EffectWords out;
    QStringList words = effect.split(QRegularExpression(QStringLiteral("\\s+")), Qt::SkipEmptyParts);
    if (words.isEmpty())
        return out;
    out.kind = words.takeFirst();
    const QString kind = out.kind.toLower();
    const QStringList &classes = kind == QLatin1String("code") ? codeClasses() : templateClasses();
    for (qsizetype i = 0; i < words.size(); ++i) {
        const QString word = words[i].toLower();
        if (!out.classWords.isEmpty() && classes.contains(word)) {
            out.otherClasses << words[i];
        } else if (out.classWords.isEmpty() && classes.contains(word)) {
            out.classWords << words[i];
            const bool lineClass = word == QLatin1String("line") || word == QLatin1String("pre-line");
            if (kind == QLatin1String("template") && lineClass && i + 1 < words.size() &&
                !modifierWords().contains(words[i + 1].toLower()) && !templateClasses().contains(words[i + 1].toLower()))
                out.classWords << words[++i];
        } else {
            out.modifiers << words[i];
            if (takesArgument(word) && i + 1 < words.size())
                out.modifiers << words[++i];
        }
    }
    return out;
}

QString joinEffect(const EffectWords &w)
{
    QStringList all;
    all << w.kind << w.classWords << w.otherClasses << w.modifiers;
    return all.join(QLatin1Char(' '));
}

}

TemplateEditorController::TemplateEditorController(QObject *parent) : QObject(parent)
{
    m_previewTimer.setSingleShot(true);
    m_previewTimer.setInterval(150);
    connect(&m_previewTimer, &QTimer::timeout, this, &TemplateEditorController::runPreview);
    m_commitTimer.setSingleShot(true);
    m_commitTimer.setInterval(800);
    connect(&m_commitTimer, &QTimer::timeout, this, &TemplateEditorController::commit);
}

TemplateEditorController::~TemplateEditorController() = default;

void TemplateEditorController::setSessionSource(SessionSource source)
{
    m_sessionSource = std::move(source);
    refresh();
}

void TemplateEditorController::setDocumentKey(DocumentKeySource key)
{
    m_documentKey = std::move(key);
}

void TemplateEditorController::setSessionOf(SessionOf sessionOf)
{
    m_sessionOf = std::move(sessionOf);
}

void TemplateEditorController::setHostState(HostState state)
{
    m_hostState = std::move(state);
}

void TemplateEditorController::hostChanged()
{
    std::string now = m_hostState ? m_hostState() : std::string();
    if (now == m_hostSeen)
        return;
    m_hostSeen = std::move(now);
    schedulePreview();
}

void TemplateEditorController::setTemplater(application::KaraokeTemplaterPort *templater)
{
    m_templater = templater;
    refresh();
}

void TemplateEditorController::setEditable(bool editable)
{
    if (editable == m_editable)
        return;
    m_editable = editable;
    emit changed();
}

void TemplateEditorController::setDelays(int previewMs, int commitMs)
{
    m_previewTimer.setInterval(previewMs);
    m_commitTimer.setInterval(commitMs);
}

application::EditSession *TemplateEditorController::session() const
{
    return m_sessionSource ? m_sessionSource() : nullptr;
}

const core::Document *TemplateEditorController::document() const
{
    const auto *s = session();
    return s ? &s->document() : nullptr;
}

namespace {
template <class F> void forEachRunLine(const application::EditSession &s, F &&f, bool withDraft = true)
{
    const auto draft = withDraft ? s.draftRecord() : std::nullopt;
    for (const auto *l : s.document().lines())
        f(draft && draft->id == l->id ? *draft : *l);
}
}

core::Document TemplateEditorController::runDocument() const
{
    const auto *s = session();
    core::Document doc = s->document();
    if (const auto draft = s->draftRecord())
        doc.editLine(draft->id, [&](core::LineRecord &l) { l = *draft; }, core::ChangeMark::Kept);
    return doc;
}

core::Document TemplateEditorController::pendingDocument() const
{
    core::Document doc = runDocument();
    if (m_pending && m_pending->document == documentKey() &&
        (m_pending->effect || m_pending->style || m_pending->layer)) {
        Pending fields = *m_pending;
        fields.text.reset();
        doc.editLine(fields.line, [&](core::LineRecord &l) { l = edited(l, fields); }, core::ChangeMark::Kept);
    }
    return doc;
}

const core::LineRecord *TemplateEditorController::line(core::LineId id) const
{
    const auto *doc = document();
    if (!doc)
        return nullptr;
    for (const auto *l : doc->lines())
        if (l->id == id)
            return l;
    return nullptr;
}

std::optional<core::LineRecord> TemplateEditorController::currentRecord() const
{
    const auto *l = m_current ? line(*m_current) : nullptr;
    if (!l)
        return std::nullopt;
    core::LineRecord out = *l;
    if (const auto *s = session())
        if (auto draft = s->draftRecord(); draft && draft->id == l->id)
            out = *draft;
    if (m_pending && m_pending->line == l->id && m_pending->document == documentKey())
        return edited(out, *m_pending);
    return out;
}

core::LineRecord TemplateEditorController::edited(core::LineRecord line, const Pending &pending)
{
    if (pending.text)
        (line.translation.empty() ? line.text : line.translation) = *pending.text;
    if (pending.effect)
        line.effect = *pending.effect;
    if (pending.style)
        line.style = *pending.style;
    if (pending.layer)
        line.layer = core::IntField{u8(QString::number(*pending.layer)), *pending.layer};
    return line;
}

application::EditSession *TemplateEditorController::pendingSession() const
{
    if (!m_pending)
        return nullptr;
    if (m_pending->document == documentKey())
        return session();
    return m_sessionOf ? m_sessionOf(m_pending->document) : nullptr;
}

bool TemplateEditorController::pendingOverwritten() const
{
    const auto *s = pendingSession();
    if (!s || !m_pending->base)
        return false;
    const core::LineRecord &was = *m_pending->base;
    for (const auto *now : s->document().lines())
        if (now->id == m_pending->line)
            return (m_pending->text && (now->text != was.text || now->translation != was.translation)) ||
                   (m_pending->effect && now->effect != was.effect) || (m_pending->style && now->style != was.style) ||
                   (m_pending->layer && now->layer.value != was.layer.value);
    return false;
}

std::string TemplateEditorController::keyOf(const core::LineRecord &l) const
{
    const auto join = [](const std::u8string &s) { return std::string(s.begin(), s.end()); };
    return join(l.effect) + '\x1f' + join(l.style) + '\x1f' + std::to_string(l.layer.value) + '\x1f' + join(l.text) +
           '\x1f' + join(l.translation);
}

void TemplateEditorController::takeBaseline()
{
    auto &baseline = m_baselines[documentKey()];
    baseline.clear();
    if (const auto *doc = document())
        for (const auto *l : doc->lines())
            if (application::templateKindOf(*l))
                baseline[l->id] = keyOf(*l);
}

void TemplateEditorController::refresh()
{
    const auto *s = session();
    if (s != m_seenSession) {
        commit();
        m_seenSession = s;
        m_pending.reset();
        m_commitTimer.stop();
        m_current.reset();
        m_source.reset();
        m_lastSource.reset();
        m_preview.reset();
        m_own.clear();
        m_issues.clear();
        m_runError.clear();
        m_stats.clear();
        m_replaced.clear();
        m_matched.clear();
        m_owners.clear();
        m_ownersRevision.reset();
        m_values.clear();
        m_lastApply.clear();
        m_outcome.reset();
        m_previewSnapshotKey.clear();
        stopRuns();
    }
    if (!s) {
        emit changed();
        emit previewChanged();
        emit videoChanged();
        return;
    }
    if (m_pending && pendingOverwritten()) {
        m_pending.reset();
        m_commitTimer.stop();
    }
    if (!m_baselines.contains(documentKey()))
        takeBaseline();
    if (const auto it = m_appliedElsewhere.find(documentKey()); it != m_appliedElsewhere.end()) {
        const std::string report = std::move(it->second);
        m_appliedElsewhere.erase(it);
        applied(report);
    }
    const auto &doc = s->document();
    const auto active = s->selection().active;
    if (const auto *l = active ? line(*active) : nullptr; l && application::templateKindOf(*l) && active != m_current)
        setCurrent(active->value);
    if (m_current && (!line(*m_current) || !application::templateKindOf(*line(*m_current)))) {
        m_pending.reset();
        m_current.reset();
    }
    if (!m_current)
        for (const auto *l : doc.lines())
            if (application::templateKindOf(*l)) {
                m_current = l->id;
                break;
            }
    for (auto it = m_replaced.begin(); it != m_replaced.end();)
        it = line(it->first) ? std::next(it) : m_replaced.erase(it);
    updateSource();
    const bool ready = available();
    const bool becameReady = ready && !m_wasAvailable;
    const bool unloaded = !ready && m_wasAvailable;
    m_wasAvailable = ready;
    if (becameReady)
        m_previewSnapshotKey.clear();
    if ((!trusted() || unloaded) && (m_preview || m_previewing || !m_issues.empty() || !m_runError.isEmpty()))
        clearPreview();
    const auto draft = s->draftRecord();
    const std::string drafted =
        draft ? std::to_string(draft->id.value) + '\n' + application::macroLineOf(*draft).raw + '\x1f' +
                    std::string(draft->translation.begin(), draft->translation.end())
              : std::string();
    if (s->revision() != m_seenRevision || becameReady || drafted != m_seenDraft) {
        m_seenDraft = drafted;
        m_seenRevision = s->revision();
        if (s->revision() != m_applyRevision) {
            m_lastApply.clear();
            m_outcome.reset();
        }
        schedulePreview();
    }
    hostChanged();
    emit changed();
}

void TemplateEditorController::updateSource()
{
    const auto *s = session();
    std::optional<core::Document> drafted;
    if (s && (s->draftRecord() || (m_pending && m_pending->document == documentKey())))
        drafted = pendingDocument();
    const core::Document *doc = drafted ? &*drafted : s ? &s->document() : nullptr;
    std::optional<core::LineId> source =
        doc ? application::templatePreviewSource(*doc, s->selection().active, m_lastSource) : std::nullopt;
    const auto active = s ? s->selection().active : std::nullopt;
    const core::LineRecord *activeLine = nullptr;
    if (active && doc)
        for (const auto *l : doc->lines())
            if (l->id == *active)
                activeLine = l;
    bool unknown = false;
    if (const auto *l = activeLine;
        l && application::isGeneratedLine(*l) && l->generatedFrom.value == 0) {
        if (m_ownersRevision == s->revision()) {
            const auto owner = m_owners.find(*active);
            unknown = owner == m_owners.end();
            source = unknown ? std::nullopt : std::optional(owner->second);
        } else if (m_ownersAsked == s->revision() || askOwners()) {
            return;
        }
    }
    if (unknown != m_sourceUnknown) {
        m_sourceUnknown = unknown;
        emit previewChanged();
    }
    if (source == m_source)
        return;
    m_source = source;
    if (source)
        m_lastSource = source;
    stopRuns();
    m_preview.reset();
    m_own.clear();
    m_issues.clear();
    m_runError.clear();
    m_previewKept = false;
    m_previewSeconds = 0;
    m_values.clear();
    m_previewSnapshotKey.clear();
    emit previewChanged();
    emit valuesChanged();
    emit videoChanged();
    schedulePreview();
}

void TemplateEditorController::clearPreview()
{
    stopRuns();
    m_preview.reset();
    m_own.clear();
    m_issues.clear();
    m_runError.clear();
    m_previewKept = false;
    m_previewSnapshotKey.clear();
    emit previewChanged();
    emit videoChanged();
}

void TemplateEditorController::stopRuns()
{
    ++m_generation;
    m_running = false;
    m_previewing = false;
    m_ownersAsked.reset();
    if (m_templater)
        m_templater->cancelPreview();
}

bool TemplateEditorController::askOwners()
{
    auto *s = session();
    if (!s || !m_shown || !available() || !trusted() || !trustedIn(*s, documentKey(), false))
        return false;
    const auto snapshot = application::templateOwnersSnapshot(s->document());
    if (!snapshot) {
        m_owners.clear();
        m_ownersRevision = s->revision();
        return false;
    }
    stopRuns();
    const std::uint64_t revision = s->revision();
    m_ownersAsked = revision;
    emit changed();
    QPointer<TemplateEditorController> self = this;
    const std::uint64_t generation = m_generation;
    const DocumentKey key = documentKey();
    m_templater->preview(*snapshot, [self, generation, key, revision](application::KaraokeTemplaterPort::Preview p) {
        if (!self || generation != self->m_generation)
            return;
        self->m_ownersAsked.reset();
        const auto *now = self->session();
        if (now && self->documentKey() == key && now->revision() == revision) {
            self->m_owners = p.result ? application::templateOwners(now->document(), *p.result)
                                      : std::map<core::LineId, core::LineId>{};
            self->m_ownersRevision = revision;
        }
        self->m_previewSnapshotKey.clear();
        self->refresh();
        self->schedulePreview();
    });
    return true;
}

void TemplateEditorController::setShown(bool shown)
{
    if (shown == m_shown)
        return;
    m_shown = shown;
    if (shown) {
        m_previewSnapshotKey.clear();
        refresh();
        schedulePreview();
    } else {
        commit();
        m_previewTimer.stop();
        stopRuns();
    }
    emit changed();
    emit previewChanged();
    emit videoChanged();
}

bool TemplateEditorController::available() const
{
    return session() && m_templater && m_templater->available();
}

int TemplateEditorController::templateCount() const
{
    int n = 0;
    if (const auto *doc = document())
        for (const auto *l : doc->lines())
            n += application::templateKindOf(*l) == application::TemplateKind::Template;
    return n;
}

int TemplateEditorController::codeCount() const
{
    int n = 0;
    if (const auto *doc = document())
        for (const auto *l : doc->lines())
            n += application::templateKindOf(*l) == application::TemplateKind::Code;
    return n;
}

int TemplateEditorController::karaokeCount() const
{
    int n = 0;
    if (const auto *doc = document())
        for (const auto *l : doc->lines())
            n += application::isKaraokeLine(*l);
    return n;
}

QVariantList TemplateEditorController::templates() const
{
    QVariantList out;
    const auto *doc = document();
    if (!doc)
        return out;
    int number = 0;
    for (const auto *l : doc->lines()) {
        ++number;
        const auto kind = application::templateKindOf(*l);
        if (!kind)
            continue;
        const core::LineRecord r = (m_current == l->id) ? *currentRecord() : *l;
        const auto stats = m_stats.find(l->id);
        static const std::map<core::LineId, std::string> none;
        const auto ours = m_baselines.find(documentKey());
        const auto &baseline = ours == m_baselines.end() ? none : ours->second;
        const auto base = baseline.find(l->id);
        const bool problem = std::ranges::any_of(m_issues, [&](const Issue &i) { return i.line == l->id; })
                             || (m_outcome && m_outcome->issue && m_outcome->issue->line == l->id);
        out.append(QVariantMap{
            {QStringLiteral("id"), QVariant::fromValue<qulonglong>(l->id.value)},
            {QStringLiteral("number"), number},
            {QStringLiteral("kind"), *kind == application::TemplateKind::Code ? QStringLiteral("code")
                                                                               : QStringLiteral("template")},
            {QStringLiteral("effect"), qs(r.effect)},
            {QStringLiteral("style"), qs(r.style)},
            {QStringLiteral("actor"), qs(r.actor)},
            {QStringLiteral("text"), qs(r.translation.empty() ? r.text : r.translation)},
            {QStringLiteral("generated"), stats == m_stats.end() ? -1 : stats->second.generated},
            {QStringLiteral("seconds"), stats == m_stats.end() ? -1.0 : stats->second.seconds},
            {QStringLiteral("changed"), base == baseline.end() || base->second != keyOf(r)},
            {QStringLiteral("problem"), problem},
        });
    }
    return out;
}

void TemplateEditorController::setCurrent(qulonglong id)
{
    const core::LineId next{id};
    if (m_current == next)
        return;
    const auto *l = line(next);
    if (!l || !application::templateKindOf(*l))
        return;
    commit();
    if (m_pending)
        return;
    m_current = next;
    emit changed();
    emit previewChanged();
    schedulePreview();
}

int TemplateEditorController::currentNumber() const
{
    const auto *doc = document();
    if (!doc || !m_current)
        return 0;
    const auto lines = doc->lines();
    const auto it = std::ranges::find_if(lines, [&](const core::LineRecord *l) { return l->id == *m_current; });
    return it == lines.end() ? 0 : static_cast<int>(it - lines.begin()) + 1;
}

bool TemplateEditorController::currentIsCode() const
{
    const auto r = currentRecord();
    return r && application::templateKindOf(*r) == application::TemplateKind::Code;
}

QString TemplateEditorController::effect() const
{
    const auto r = currentRecord();
    return r ? qs(r->effect) : QString();
}

QString TemplateEditorController::style() const
{
    const auto r = currentRecord();
    return r ? qs(r->style) : QString();
}

int TemplateEditorController::layer() const
{
    const auto r = currentRecord();
    return r ? static_cast<int>(r->layer.value) : 0;
}

QString TemplateEditorController::text() const
{
    const auto r = currentRecord();
    return r ? qs(r->translation.empty() ? r->text : r->translation) : QString();
}

QStringList TemplateEditorController::styles() const
{
    QStringList out;
    if (const auto *doc = document())
        for (const auto &section : doc->sections())
            for (const auto &record : section.records)
                if (const auto *st = std::get_if<core::StyleRecord>(&record))
                    out << qs(st->name);
    return out;
}

QString TemplateEditorController::problem() const
{
    for (const auto &i : m_issues)
        if (m_current && i.line == *m_current)
            return i.message;
    return m_runError;
}

QVariantList TemplateEditorController::problemRange() const
{
    for (const auto &i : m_issues) {
        if (!m_current || i.line != *m_current || i.start < 1)
            continue;
        return charRange(text(), i.start, i.length);
    }
    return {};
}

bool TemplateEditorController::hasProblems() const
{
    return !m_issues.empty() || !m_runError.isEmpty();
}

int TemplateEditorController::sourceNumber() const
{
    const auto *doc = document();
    if (!doc || !m_source)
        return 0;
    const auto lines = doc->lines();
    const auto it = std::ranges::find_if(lines, [&](const core::LineRecord *l) { return l->id == *m_source; });
    return it == lines.end() ? 0 : static_cast<int>(it - lines.begin()) + 1;
}

QString TemplateEditorController::sourceStyle() const
{
    const auto l = sourceRecord();
    return l ? qs(l->style) : QString();
}

QString TemplateEditorController::sourceText() const
{
    const auto l = sourceRecord();
    return l ? withoutTags(l->translation.empty() ? l->text : l->translation) : QString();
}

std::optional<core::LineRecord> TemplateEditorController::sourceRecord() const
{
    std::optional<core::LineRecord> out;
    if (const auto *s = m_source ? session() : nullptr)
        if (const auto draft = s->draftRecord(); draft && draft->id == *m_source)
            out = draft;
    if (const auto *l = !out && m_source ? line(*m_source) : nullptr)
        out = *l;
    if (out && m_pending && m_pending->line == out->id && m_pending->document == documentKey())
        out = edited(*out, *m_pending);
    return out;
}

int TemplateEditorController::sourceStartMs() const
{
    const auto r = sourceRecord();
    return r ? static_cast<int>(msOf(r->start)) : 0;
}

int TemplateEditorController::sourceEndMs() const
{
    const auto r = sourceRecord();
    return r ? static_cast<int>(msOf(r->end)) : 0;
}

QVariantList TemplateEditorController::previewLines() const
{
    QVariantList out;
    if (!m_preview)
        return out;
    for (std::size_t k = 0; k < m_preview->size(); ++k) {
        const auto &l = (*m_preview)[k];
        out.append(QVariantMap{
            {QStringLiteral("layer"), static_cast<int>(l.layer.value)},
            {QStringLiteral("start"), qs(core::legacy::assTimeText(msOf(l.start)))},
            {QStringLiteral("end"), qs(core::legacy::assTimeText(msOf(l.end)))},
            {QStringLiteral("style"), qs(l.style)},
            {QStringLiteral("text"), qs(l.translation.empty() ? l.text : l.translation)},
            {QStringLiteral("own"), k < m_own.size() && m_own[k]},
        });
    }
    return out;
}

void TemplateEditorController::setPreviewOnVideo(bool on)
{
    if (on == m_previewOnVideo)
        return;
    m_previewOnVideo = on;
    emit changed();
    emit previewChanged();
    emit videoChanged();
}

bool TemplateEditorController::videoPreview() const
{
    return m_shown && m_previewOnVideo && m_source && m_preview && line(*m_source);
}

application::TemplatePreviewWindow TemplateEditorController::videoWindow(std::int64_t timeMs, bool playing) const
{
    if (!videoPreview())
        return {};
    const auto *source = line(*m_source);
    std::int64_t from = msOf(source->start), to = msOf(source->end);
    std::vector<std::int64_t> ends;
    for (const auto &l : *m_preview) {
        from = std::min(from, msOf(l.start));
        to = std::max(to, msOf(l.end));
        ends.push_back(msOf(l.end));
    }
    if (playing && (timeMs < from || timeMs >= to)) {
        for (const auto *l : document()->lines())
            ends.push_back(msOf(l->end));
        std::ranges::sort(ends);
    }
    return application::templatePreviewWindow(timeMs, playing, from, to, ends);
}

std::optional<core::Document> TemplateEditorController::videoDocument(const core::Document &doc, std::int64_t timeMs,
                                                                      bool playing) const
{
    if (!videoPreview())
        return std::nullopt;
    const auto replaced = m_replaced.find(*m_source);
    const auto *s = session();
    const bool ownersKnown = s && m_ownersRevision == s->revision();
    return application::templatePreviewDocument(
        doc, *m_source, *m_preview, replaced == m_replaced.end() ? std::set<core::LineId>{} : replaced->second,
        videoWindow(timeMs, playing), ownersKnown ? m_owners : std::map<core::LineId, core::LineId>{},
        m_previewStyles);
}

bool TemplateEditorController::canApply() const
{
    const auto *s = session();
    return available() && m_editable && s && !s->isReadOnly() && templateCount() > 0 && !hasProblems() &&
           !previewPending();
}

bool TemplateEditorController::previewPending() const
{
    return m_shown && trusted() && (m_previewTimer.isActive() || m_previewing || m_ownersAsked);
}

TemplateEditorController::DocumentKey TemplateEditorController::documentKey() const
{
    return m_documentKey ? m_documentKey()
                         : DocumentKey{static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(session())), 0};
}

std::string TemplateEditorController::formOf(const core::LineRecord &line)
{
    const auto m = application::macroLineOf(line);
    return std::to_string(m.style.size()) + ':' + m.style + m.effect + '\n' + m.text;
}

std::string TemplateEditorController::fieldOf(const core::LineRecord &line, bool whole)
{
    const auto m = application::macroLineOf(line);
    std::string field = std::to_string(m.style.size()) + ':' + m.style + m.actor;
    // The templater substitutes $actor and $style before running !expressions!, so a `!` there is Lua.
    if (field.find('!') != std::string::npos)
        field += '\n' + m.raw + '\x1f' + m.text + '\x1f' + m.translation;
    else if (whole)
        field += '\n' + m.effect + '\x1f' + m.text + '\x1f' + m.translation;
    return field;
}

std::string TemplateEditorController::generatedKey(const core::Document &doc)
{
    std::string out;
    for (const auto *l : doc.lines())
        if (application::isGeneratedLine(*l) && l->generatedFrom.value == 0) {
            const auto text = core::legacy::assLineText(*l);
            out += std::to_string(l->id.value) + ':' + std::string(text.begin(), text.end()) + '\x1f' +
                   std::string(l->translation.begin(), l->translation.end()) + '\n';
        }
    return out;
}

std::string TemplateEditorController::headOf(const core::Document &doc)
{
    std::string out;
    const auto add = [&](std::u8string_view v) {
        out += std::to_string(v.size()) + ':';
        out.append(v.begin(), v.end());
    };
    for (const auto &section : doc.sections())
        for (const auto &record : section.records) {
            if (section.kind == core::SectionKind::ScriptInfo) {
                if (const auto *p = std::get_if<core::PropertyRecord>(&record)) {
                    out += 'I';
                    add(p->key);
                    add(p->value);
                }
            } else if (section.kind == core::SectionKind::Styles) {
                if (const auto *st = std::get_if<core::StyleRecord>(&record)) {
                    out += 'S';
                    add(st->name);
                    for (const auto &f : st->fields)
                        add(f);
                }
            }
        }
    return out;
}

namespace {

void addGraphLua(const core::LineRecord &line, std::set<std::string> &out)
{
    const auto graph = application::parseGraph(std::string(line.text.begin(), line.text.end()));
    if (!graph)
        return;
    const auto flat = application::flattenGraph(*graph);
    if (!flat)
        return;
    for (const application::GraphNode &n : flat->nodes)
        if (n.type == "lua.code")
            out.insert(application::nodeField(n, "code").dump() + '\x1f' + application::nodeField(n, "inputs").dump() +
                       '\x1f' + application::nodeField(n, "outputs").dump());
}

}

TemplateEditorController::TrustState TemplateEditorController::stateOf(const application::EditSession &s,
                                                                       bool withDraft)
{
    TrustState out;
    bool whole = false;
    forEachRunLine(s, [&](const core::LineRecord &l) {
        if (const auto kind = application::templateKindOf(l)) {
            const std::string form = formOf(l);
            out.templates += std::to_string(l.id.value) + ':' + std::to_string(form.size()) + ':' + form;
            whole = whole || *kind == application::TemplateKind::Code ||
                    application::macroLineOf(l).text.find('!') != std::string::npos;
        }
        if (!whole && application::isKaraokeLine(l)) {
            const auto m = application::macroLineOf(l);
            whole = m.style.find('!') != std::string::npos || m.actor.find('!') != std::string::npos;
        }
        if (application::graphNameOf(l))
            addGraphLua(l, out.graphLua);
    }, withDraft);
    // MUST KILL: karaoke fields join the trust state only when the Document has templates
    if (!out.templates.empty())
        forEachRunLine(s, [&](const core::LineRecord &l) {
            if (application::isKaraokeLine(l))
                out.fields.insert(fieldOf(l, whole));
        }, withDraft);
    // Templater Lua reads the Styles (orgline.styleref) and Script Info (meta) too.
    if (whole)
        out.head = headOf(s.document());
    return out;
}

bool TemplateEditorController::covers(const TrustState &chosen, const TrustState &now)
{
    return chosen.templates == now.templates && chosen.head == now.head &&
           std::ranges::includes(chosen.fields, now.fields) && std::ranges::includes(chosen.graphLua, now.graphLua);
}

bool TemplateEditorController::trustedIn(const application::EditSession &s, const DocumentKey &document,
                                         bool withDraft) const
{
    const auto it = m_trusted.find(document);
    if (it == m_trusted.end())
        return false;
    const TrustState now = stateOf(s, withDraft);
    return std::ranges::any_of(it->second, [&](const TrustState &chosen) { return covers(chosen, now); });
}

void TemplateEditorController::trust()
{
    if (const auto *s = session())
        trust(*s, documentKey());
}

void TemplateEditorController::trust(const application::EditSession &s, const DocumentKey &document)
{
    auto &states = m_trusted[document];
    TrustState now = stateOf(s);
    if (std::ranges::none_of(states, [&](const TrustState &chosen) { return covers(chosen, now); }))
        states.push_back(std::move(now));
}

bool TemplateEditorController::trusted() const
{
    const auto *s = session();
    return s && trustedIn(*s, documentKey());
}

bool TemplateEditorController::editKeepingTrust(const std::function<bool()> &edit)
{
    const bool chosen = trusted();
    if (!edit())
        return false;
    if (chosen)
        trust();
    emit changed();
    return true;
}

void TemplateEditorController::trustDocument()
{
    if (!session() || trusted())
        return;
    trust();
    m_previewSnapshotKey.clear();
    emit changed();
    updateSource();
    schedulePreview();
    emit documentTrusted();
}

int TemplateEditorController::changedNumber() const
{
    for (const QVariant &v : templates())
        if (v.toMap().value(QStringLiteral("changed")).toBool())
            return v.toMap().value(QStringLiteral("number")).toInt();
    return 0;
}

int TemplateEditorController::changedCount() const
{
    int n = 0;
    for (const QVariant &v : templates())
        n += v.toMap().value(QStringLiteral("changed")).toBool();
    return n;
}

void TemplateEditorController::edit(const Pending &change)
{
    if (!m_editable || !m_current || !line(*m_current))
        return;
    if (m_pending && (m_pending->line != *m_current || m_pending->document != documentKey())) {
        commit();
        if (m_pending)
            return;
    }
    if (!m_pending)
        m_pending = Pending{*m_current, {}, {}, {}, {}, documentKey(), *line(*m_current)};
    if (change.text)
        m_pending->text = change.text;
    if (change.effect)
        m_pending->effect = change.effect;
    if (change.style)
        m_pending->style = change.style;
    if (change.layer)
        m_pending->layer = change.layer;
    m_lastApply.clear();
    m_outcome.reset();
    m_commitTimer.start();
    if (change.effect)
        updateSource();
    emit changed();
    schedulePreview();
}

void TemplateEditorController::setText(const QString &text)
{
    if (text != this->text())
        edit(Pending{{}, u8(text), {}, {}, {}});
}

void TemplateEditorController::setEffect(const QString &effect)
{
    if (effect != this->effect())
        edit(Pending{{}, {}, u8(effect), {}, {}});
}

void TemplateEditorController::setStyle(const QString &style)
{
    if (style == this->style())
        return;
    edit(Pending{{}, {}, {}, u8(style), {}});
    commit();
}

void TemplateEditorController::setLayer(int layer)
{
    if (layer == this->layer())
        return;
    edit(Pending{{}, {}, {}, {}, layer});
    commit();
}

void TemplateEditorController::commit()
{
    if (!m_pending)
        return;
    auto *s = pendingSession();
    const Pending change = *m_pending;
    const auto lineOf = [&]() -> const core::LineRecord * {
        for (const auto *l : s->document().lines())
            if (l->id == change.line)
                return l;
        return nullptr;
    };
    const auto drop = [&] {
        m_pending.reset();
        m_commitTimer.stop();
        emit changed();
    };
    const core::LineRecord *was = s ? lineOf() : nullptr;
    if (!was || pendingOverwritten())
        return drop();
    if (s->draftLine() == change.line) {
        if (!s->commitDraft() && s->draftLine() == change.line) {
            m_commitTimer.start();
            return;
        }
        was = lineOf();
    }
    if (!was || keyOf(edited(*was, change)) == keyOf(*was))
        return drop();
    // MUST KILL: chosen must be read after the draft commit above
    const bool chosen = was && application::templateKindOf(*was) && trustedIn(*s, change.document);
    application::Command command;
    command.name = "Edit template";
    command.expectedRevision = s->revision();
    command.touches = {change.line};
    command.apply = [change](core::Document &doc) {
        return doc.editLine(change.line, [&](core::LineRecord &l) { l = edited(l, change); });
    };
    if (!s->run(command)) {
        m_commitTimer.start();
        return;
    }
    m_pending.reset();
    m_commitTimer.stop();
    if (chosen)
        trust(*s, change.document);
    if (s == session()) {
        m_seenRevision = s->revision();
        emit documentEdited();
    } else {
        emit otherDocumentEdited(change.document);
        QMetaObject::invokeMethod(this, &TemplateEditorController::documentEdited, Qt::QueuedConnection);
    }
    emit changed();
}

bool TemplateEditorController::canApplySelected() const
{
    const auto *s = session();
    if (!canApply() || !s)
        return false;
    const core::Document doc = runDocument();
    std::set<core::LineId> karaoke;
    for (const auto *l : doc.lines())
        if (application::isKaraokeLine(*l))
            karaoke.insert(l->id);
    return std::ranges::any_of(doc.lines(), [&](const core::LineRecord *l) {
        return s->selection().selected.contains(l->id) &&
               (karaoke.contains(l->id) || (application::isGeneratedLine(*l) && karaoke.contains(l->generatedFrom)));
    });
}

bool TemplateEditorController::apply(bool selectedOnly)
{
    commit();
    if (m_previewTimer.isActive()) {
        m_previewTimer.stop();
        runPreview();
    }
    if (!(selectedOnly ? canApplySelected() : canApply()) || m_pending)
        return false;
    return m_templater->apply(selectedOnly);
}

void TemplateEditorController::applied(const std::string &report, std::optional<DocumentKey> ranOn)
{
    if (ranOn && *ranOn != documentKey()) {
        m_appliedElsewhere[*ranOn] = report;
        return;
    }
    const QJsonObject o = reportOf(report);
    const auto *doc = document();
    if (o.isEmpty() || !doc)
        return;
    const auto lines = doc->lines();
    m_stats.clear();
    for (const QJsonValue v : o.value(QLatin1String("templates")).toArray()) {
        const QJsonObject t = v.toObject();
        const int number = t.value(QLatin1String("line")).toInt();
        if (number >= 1 && static_cast<std::size_t>(number) <= lines.size())
            m_stats[lines[static_cast<std::size_t>(number) - 1]->id] = {
                t.value(QLatin1String("generated")).toInt(), t.value(QLatin1String("seconds")).toDouble()};
    }
    m_lastApply = {{QStringLiteral("lines"), o.value(QLatin1String("generated")).toInt()},
                   {QStringLiteral("karaokeLines"), o.value(QLatin1String("karaoke_lines")).toInt()},
                   {QStringLiteral("seconds"), o.value(QLatin1String("seconds")).toDouble()},
                   {QStringLiteral("problems"), o.value(QLatin1String("problems")).toInt()}};
    m_outcome.reset();
    const QJsonArray issues = o.value(QLatin1String("issues")).toArray();
    const int number = issues.isEmpty() ? 0 : issues.first().toObject().value(QLatin1String("line")).toInt();
    if (number >= 1 && static_cast<std::size_t>(number) <= lines.size()) {
        const QJsonObject first = issues.first().toObject();
        const auto *l = lines[static_cast<std::size_t>(number) - 1];
        const auto [codeLine, said] = luaMessage(first.value(QLatin1String("message")).toString());
        const bool code = application::templateKindOf(*l) == application::TemplateKind::Code;
        const QString where = code && codeLine > 0
                                  //: Where a template stopped: %1 the template's Effect, %2 the line of its code, %3 Lua's message
                                  ? QCoreApplication::translate("HikariSub.TemplateEditor", "%1, line %2: %3")
                                        .arg(qs(l->effect)).arg(codeLine).arg(said)
                                  //: Where a template stopped: %1 the template's Effect, %2 Lua's message
                                  : QCoreApplication::translate("HikariSub.TemplateEditor", "%1: %2").arg(qs(l->effect), said);
        const auto more = static_cast<int>(issues.size()) - 1;
        m_outcome = Outcome{
            QStringLiteral("problems"),
            more > 0 ? QCoreApplication::translate("HikariSub.TemplateEditor",
                                                   "Templates applied with problems: %1 (and %n more).", nullptr, more)
                           .arg(where)
                     : QCoreApplication::translate("HikariSub.TemplateEditor", "Templates applied with problems: %1.")
                           .arg(where),
            Issue{l->id, said, first.value(QLatin1String("start")).toInt(), first.value(QLatin1String("length")).toInt()},
            code ? codeLine : 0, 0};
        if (application::templateKindOf(*l))
            setCurrent(l->id.value);
    }
    if (o.value(QLatin1String("mode")).toString() != QLatin1String("selected"))
        takeBaseline();
    trust();
    if (const auto *ss = session())
        m_applyRevision = ss->revision();
    m_replaced.clear();
    m_matched.clear();
    m_previewSnapshotKey.clear();
    emit changed();
}

namespace {
std::u8string u8(std::string_view s)
{
    return {s.begin(), s.end()};
}
}

void TemplateEditorController::runStarted(DocumentKey ranOn)
{
    m_applyingOn = ranOn;
    if (ranOn == documentKey())
        m_outcome.reset();
    emit changed();
}

void TemplateEditorController::runEnded(const QString &ended, const QString &text, int runId, DocumentKey ranOn)
{
    m_applyingOn.reset();
    if (ranOn != documentKey()) {
        emit changed();
        return;
    }
    static const QStringList stopped{QStringLiteral("refused"), QStringLiteral("failed"), QStringLiteral("lost"),
                                     QStringLiteral("stopped")};
    if (stopped.contains(ended)) {
        const QString said = luaMessage(text).second;
        m_outcome = Outcome{QStringLiteral("stopped"),
                            QCoreApplication::translate("HikariSub.TemplateEditor", "Templates not applied: %1.")
                                .arg(said.isEmpty() ? QCoreApplication::translate("HikariSub.TemplateEditor",
                                                                                  "the templater stopped before it finished")
                                                    : said),
                            std::nullopt, 0, runId};
        if (const auto *ss = session())
            m_applyRevision = ss->revision();
    } else if (m_outcome) {
        m_outcome->runId = runId;
    }
    emit changed();
}

bool TemplateEditorController::applying() const
{
    return m_applyingOn && *m_applyingOn == documentKey();
}

QVariantMap TemplateEditorController::outcome() const
{
    if (!m_outcome)
        return {};
    QVariantMap out{{QStringLiteral("kind"), m_outcome->kind},
                    {QStringLiteral("text"), m_outcome->text},
                    {QStringLiteral("runId"), m_outcome->runId}};
    if (m_outcome->issue)
        out.insert(QStringLiteral("line"), QVariant::fromValue<qulonglong>(m_outcome->issue->line.value));
    return out;
}

QVariantList TemplateEditorController::outcomeRange() const
{
    if (!m_outcome || !m_outcome->issue || !m_current || m_outcome->issue->line != *m_current)
        return {};
    const QString t = text();
    const Issue &issue = *m_outcome->issue;
    if (issue.start >= 1)
        return charRange(t, issue.start, issue.length);
    if (m_outcome->codeLine < 1)
        return {};
    qsizetype from = 0;
    for (int k = 1; k < m_outcome->codeLine; ++k) {
        from = t.indexOf(QLatin1Char('\n'), from);
        if (from < 0)
            return {};
        ++from;
    }
    const qsizetype to = t.indexOf(QLatin1Char('\n'), from);
    return {static_cast<int>(from), static_cast<int>(to < 0 ? t.size() : to)};
}

std::optional<application::karaoke_templates::Mode> TemplateEditorController::decidedMode() const
{
    const auto *s = session();
    if (!s)
        return std::nullopt;
    const ModeSeen seen{documentKey(), s->revision()};
    if (m_modeSeen != seen) {
        m_modeSeen = seen;
        m_decidedMode = application::karaoke_templates::decidedMode(s->document());
    }
    return m_decidedMode;
}

bool TemplateEditorController::karaOKMode() const
{
    namespace kt = application::karaoke_templates;
    const auto *s = session();
    return s && decidedMode().value_or(s->isNewDocument() ? kt::Mode::KaraOK : kt::Mode::Stock) == kt::Mode::KaraOK;
}

bool TemplateEditorController::modeUndecided() const
{
    return session() && !decidedMode();
}

bool TemplateEditorController::karaOKPresetsUsable() const
{
    return karaOKMode() || modeUndecided();
}

QString TemplateEditorController::effectInMode(const QString &stockEffect) const
{
    return karaOKMode() ? QString::fromStdString(application::karaoke_templates::karaOKEffect(stockEffect.toStdString()))
                        : stockEffect;
}

QString TemplateEditorController::stockEffectOf(const QString &effect) const
{
    return karaOKMode() ? QString::fromStdString(application::karaoke_templates::stockEffect(effect.toStdString())) : effect;
}

bool TemplateEditorController::modeInFile() const
{
    const auto *doc = document();
    const auto line = doc ? doc->scriptInfo(u8(application::karaoke_templates::kModeKey)) : std::nullopt;
    return line && application::karaoke_templates::modeOfLine(std::string(line->begin(), line->end()));
}

bool TemplateEditorController::setKaraOKMode(bool karaOK)
{
    commit();
    auto *s = session();
    if (!s || !m_editable || (modeInFile() && karaOKMode() == karaOK))
        return false;
    namespace kt = application::karaoke_templates;
    const std::u8string value = u8(karaOK ? kt::kModeKaraOK : kt::kModeStock);
    application::Command command;
    command.name = "Set template mode";
    command.expectedRevision = s->revision();
    command.apply = [&](core::Document &doc) { return doc.setScriptInfo(u8(kt::kModeKey), value); };
    const bool chosen = trusted();
    if (!s->run(command))
        return false;
    if (chosen)
        trust();
    m_seenRevision = s->revision();
    emit documentEdited();
    emit changed();
    schedulePreview();
    return true;
}

bool TemplateEditorController::insertTemplate(const QString &effect)
{
    application::MacroDialogueLine d;
    d.effect = effectInMode(effect).toStdString();
    return insertLines("New template", {d}, karaOKMode() && modeUndecided());
}

namespace {

std::optional<application::KaraokePreset> readPreset(const QByteArray &bytes)
{
    return application::readKaraokePreset(std::as_bytes(std::span(bytes.constData(), static_cast<std::size_t>(bytes.size()))));
}

QByteArray presetBytes(int index)
{
    const int builtIn = static_cast<int>(std::size(kPresets));
    QFile file;
    if (index >= 0 && index < builtIn) {
        file.setFileName(QStringLiteral(":/hikari/ui/karaoke-presets/") + QLatin1String(kPresets[index].file));
    } else {
        const auto plugins = application::pluginContent().karaokePresets;
        if (index < builtIn || index - builtIn >= static_cast<int>(plugins.size()))
            return {};
        file.setFileName(QString::fromStdU16String(plugins[std::size_t(index - builtIn)].file.u16string()));
    }
    return file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
}

QString fromU8(const std::u8string &s)
{
    return QString::fromUtf8(reinterpret_cast<const char *>(s.data()), static_cast<qsizetype>(s.size()));
}

}

QVariantList TemplateEditorController::presets()
{
    QVariantList out;
    for (const auto &p : kPresets)
        out << QVariantMap{{QStringLiteral("title"), translated(p.title)},
                           {QStringLiteral("description"), translated(p.description)},
                           {QStringLiteral("file"), QLatin1String(p.file)},
                           {QStringLiteral("karaOK"), p.karaOK}};
    int index = static_cast<int>(std::size(kPresets));
    for (const auto &plugin : application::pluginContent().karaokePresets) {
        const auto preset = readPreset(presetBytes(index++));
        const QString title = preset ? fromU8(preset->title) : QString::fromStdU16String(plugin.file.filename().u16string());
        out << QVariantMap{
            //: A plugin's karaoke preset in the Template editor: the preset's title, then the plugin's name.
            {QStringLiteral("title"), QCoreApplication::translate("HikariSub.TemplateEditor", "%1 (%2)").arg(title, fromU8(plugin.pluginName))},
            {QStringLiteral("description"), preset ? fromU8(preset->description) : QString()},
            {QStringLiteral("karaOK"), preset && preset->karaOK},
            {QStringLiteral("plugin"), fromU8(plugin.pluginName)}};
    }
    return out;
}

bool TemplateEditorController::insertPreset(int index)
{
    const QByteArray bytes = presetBytes(index);
    const auto preset = readPreset(bytes);
    if (!preset || (preset->karaOK && !karaOKPresetsUsable()))
        return false;
    const bool translate = karaOKMode() && !preset->karaOK;
    std::vector<application::MacroDialogueLine> lines;
    for (const auto &l : preset->lines) {
        application::MacroDialogueLine d;
        d.layer = static_cast<int>(l.layer);
        d.effect = std::string(l.effect.begin(), l.effect.end());
        if (translate)
            d.effect = application::karaoke_templates::karaOKEffect(d.effect);
        d.text = std::string(l.text.begin(), l.text.end());
        lines.push_back(std::move(d));
    }
    return insertLines("New template from preset", std::move(lines),
                       (karaOKMode() || preset->karaOK) && modeUndecided());
}

bool TemplateEditorController::insertLines(const char *commandName, std::vector<application::MacroDialogueLine> made,
                                           bool writeKaraOKMode)
{
    commit();
    auto *s = session();
    if (!s || !m_editable || made.empty())
        return false;
    const auto firstOf = [](const auto &lines) {
        return std::ranges::find_if(lines, [](const core::LineRecord *l) { return application::isKaraokeLine(*l); });
    };
    if (const auto lines = s->document().lines(); firstOf(lines) != lines.end() && s->draftLine() == (*firstOf(lines))->id)
        if (!s->commitDraft() && s->draftLine())
            return false;
    const auto all = s->document().lines();
    const auto first = firstOf(all);
    std::string style;
    if (first != all.end())
        style = std::string((*first)->style.begin(), (*first)->style.end());
    else if (const auto names = styles(); !names.isEmpty())
        style = names.front().toStdString();
    std::vector<core::LineRecord> fresh;
    for (auto &d : made) {
        d.comment = true;
        d.style = style;
        fresh.push_back(application::lineOfMacro(d));
    }
    std::optional<core::LineId> added;
    application::Command command;
    command.name = commandName;
    command.expectedRevision = s->revision();
    if (first != all.end())
        command.touches = {(*first)->id};
    const std::optional<core::LineId> before = first != all.end() ? std::optional((*first)->id) : std::nullopt;
    command.apply = [&](core::Document &doc) {
        namespace kt = application::karaoke_templates;
        if (writeKaraOKMode && !doc.setScriptInfo(u8(kt::kModeKey), u8(kt::kModeKaraOK)))
            return false;
        for (const auto &l : fresh) {
            const auto id = before ? doc.insertLineBefore(*before, l) : doc.appendLine(l);
            if (!id)
                return false;
            added = added.value_or(*id);
        }
        return true;
    };
    const bool chosen = trusted();
    if (!s->run(command) || !added)
        return false;
    if (chosen)
        trust();
    m_seenRevision = s->revision();
    m_current = *added;
    emit documentEdited();
    emit changed();
    schedulePreview();
    return true;
}

std::map<core::LineId, std::u8string> TemplateEditorController::pendingTexts() const
{
    std::map<core::LineId, std::u8string> out;
    if (m_pending && m_pending->text && m_pending->document == documentKey())
        out[m_pending->line] = *m_pending->text;
    return out;
}

void TemplateEditorController::schedulePreview()
{
    if (!m_shown || !m_templater || !trusted())
        return;
    const bool was = previewPending();
    m_previewTimer.start();
    if (!was)
        emit changed();
}

void TemplateEditorController::runPreview()
{
    if (m_ownersAsked)
        return;
    if (!m_shown || !available() || !m_source || !trusted()) {
        m_running = false;
        m_previewing = false;
        emit changed();
        return;
    }
    core::Document seen = pendingDocument();
    if (std::ranges::none_of(seen.lines(), [](const core::LineRecord *l) {
            return application::templateKindOf(*l) == application::TemplateKind::Template;
        })) {
        if (m_preview || m_running || m_previewing || !m_issues.empty() || !m_runError.isEmpty())
            clearPreview();
        m_running = false;
        m_previewing = false;
        emit changed();
        return;
    }
    auto snapshot = application::templatePreviewSnapshot(seen, *m_source, pendingTexts());
    if (!snapshot)
        return;
    std::string key = std::to_string(m_current ? m_current->value : 0) + '\n';
    m_hostSeen = m_hostState ? m_hostState() : std::string();
    key += m_hostSeen + '\n';
    for (const auto &i : snapshot->info)
        key += i.key + ':' + i.value + '\n';
    for (const auto &d : snapshot->dialogues)
        key += d.raw + '\n' + d.text + '\n';
    for (const auto &st : snapshot->styles)
        for (const auto &f : st.fields)
            key += f + ',';
    key += '\n' + generatedKey(*document());
    if (key == m_previewSnapshotKey && !m_running) {
        emit changed();
        return;
    }
    m_previewSnapshotKey = key;
    m_previewSnapshot = std::move(snapshot);
    m_previewSeen = std::move(seen);
    const std::uint64_t generation = ++m_generation;
    m_running = true;
    m_previewing = true;
    runChain(generation);
}

void TemplateEditorController::runChain(std::uint64_t generation)
{
    const core::Document &doc = *m_previewSeen;
    const core::LineId source = *m_source;
    const auto lines = doc.lines();
    const bool marked = std::ranges::any_of(lines, [&](const core::LineRecord *l) { return l->generatedFrom == source; });
    std::set<core::LineId> unmarked;
    for (const auto *l : lines)
        if (application::isGeneratedLine(*l) && l->generatedFrom.value == 0)
            unmarked.insert(l->id);
    QPointer<TemplateEditorController> self = this;
    const auto matched = m_matched.find(source);
    std::string generated = unmarked.empty() ? std::string() : generatedKey(*document());
    const auto *s = session();
    const bool fileChosen = s && trustedIn(*s, documentKey(), false);
    if (!marked && !unmarked.empty() && fileChosen &&
        (matched == m_matched.end() || matched->second != generated)) {
        application::Selection selection;
        selection.active = source;
        selection.selected = {source};
        const auto whole = application::macroSnapshotOf(*document(), selection);
        m_templater->preview(whole, [self, generation, whole, source,
                                     generated](application::KaraokeTemplaterPort::Preview p) {
            if (!self || generation != self->m_generation)
                return;
            if (!p.result) {
                self->m_previewSnapshotKey.clear();
                self->previewed(generation, std::move(p), *self->m_previewSnapshot);
                return;
            }
            self->m_matched[source] = generated;
            std::set<std::uint64_t> kept;
            for (const auto &d : p.result->dialogues)
                kept.insert(d.id);
            std::set<core::LineId> gone;
            for (const auto &d : whole.dialogues)
                if (!kept.contains(d.id))
                    gone.insert(core::LineId{d.id});
            self->m_replaced[source] = std::move(gone);
            self->runChain(generation);
        });
        return;
    }
    const auto replaced = m_replaced.find(source);
    if (!marked && !unmarked.empty() && (replaced == m_replaced.end() || replaced->second.empty()) && s &&
        m_ownersRevision != s->revision() && askOwners())
        return;
    const auto snapshot = *m_previewSnapshot;
    m_templater->preview(snapshot, [self, generation, snapshot](application::KaraokeTemplaterPort::Preview p) {
        if (self && generation == self->m_generation)
            self->previewed(generation, std::move(p), snapshot);
    });
}

void TemplateEditorController::previewed(std::uint64_t generation, application::KaraokeTemplaterPort::Preview p,
                                         const application::MacroSnapshot &snapshot)
{
    const core::LineId source = *m_source;
    m_issues.clear();
    m_runError.clear();
    bool worked = false;
    if (!p.result) {
        m_runError = QString::fromStdString(p.error).trimmed();
        if (m_runError.isEmpty())
            m_runError = QCoreApplication::translate("HikariSub.TemplateEditor",
                                                     "The templater stopped before it finished.");
    } else {
        const QJsonObject report = reportOf(p.result->report);
        m_stats.clear();
        for (const QJsonValue v : report.value(QLatin1String("templates")).toArray()) {
            const QJsonObject t = v.toObject();
            if (const auto id = application::templatePreviewLineOf(snapshot, t.value(QLatin1String("line")).toInt()))
                m_stats[*id] = {t.value(QLatin1String("generated")).toInt(),
                                t.value(QLatin1String("seconds")).toDouble()};
        }
        for (const QJsonValue v : report.value(QLatin1String("issues")).toArray()) {
            const QJsonObject i = v.toObject();
            if (const auto id = application::templatePreviewLineOf(snapshot, i.value(QLatin1String("line")).toInt()))
                m_issues.push_back({*id, i.value(QLatin1String("message")).toString(),
                                    i.value(QLatin1String("start")).toInt(), i.value(QLatin1String("length")).toInt()});
        }
        worked = report.value(QLatin1String("problems")).toInt() == 0;
        if (worked) {
            m_preview = application::templatePreviewLines(*p.result, source);
            m_previewStyles = application::templatePreviewStyles(snapshot, *p.result);
            m_own = boost::dynamic_bitset<>(m_preview->size());
            m_previewSeconds = report.value(QLatin1String("seconds")).toDouble();
        }
    }
    m_previewKept = !worked && m_preview.has_value();
    m_previewing = false;
    emit changed();
    emit previewChanged();
    emit videoChanged();
    if (!worked || currentIsCode() || !m_current || m_preview->empty()) {
        finishChain(generation);
        return;
    }
    application::MacroSnapshot without = snapshot;
    const auto at = std::ranges::find_if(without.dialogues, [&](const auto &d) { return d.id == m_current->value; });
    if (at == without.dialogues.end()) {
        finishChain(generation);
        return;
    }
    if (m_source && *m_source == *m_current)
        at->effect = "karaoke";
    else
        *at = application::templatePlaceholder();
    QPointer<TemplateEditorController> self = this;
    m_templater->preview(without, [self, generation](application::KaraokeTemplaterPort::Preview other) {
        if (self && generation == self->m_generation)
            self->markOwn(generation, std::move(other));
    });
}

void TemplateEditorController::markOwn(std::uint64_t generation, application::KaraokeTemplaterPort::Preview without)
{
    if (without.result && m_preview && m_source) {
        const auto keyOf = [](const core::LineRecord &l) {
            return core::legacy::assLineText(l) + u8'\x1f' + l.translation;
        };
        std::multiset<std::u8string> others;
        for (const auto &l : application::templatePreviewLines(*without.result, *m_source))
            others.insert(keyOf(l));
        m_own = boost::dynamic_bitset<>(m_preview->size());
        for (std::size_t k = 0; k < m_preview->size(); ++k) {
            const auto it = others.find(keyOf((*m_preview)[k]));
            if (it == others.end())
                m_own[k] = true;
            else
                others.erase(it);
        }
        emit previewChanged();
    }
    finishChain(generation);
}

void TemplateEditorController::finishChain(std::uint64_t generation)
{
    m_running = false;
    m_previewing = false;
    emit changed();
    if (m_wantValues)
        runValues(generation);
}

void TemplateEditorController::requestValues()
{
    m_wantValues = true;
    if (!m_running && !m_previewTimer.isActive())
        runValues(m_generation);
}

void TemplateEditorController::runValues(std::uint64_t generation)
{
    if (!session() || !m_source || !available() || !trusted() || m_ownersAsked)
        return;
    const core::Document doc = pendingDocument();
    auto snapshot = application::templatePreviewSnapshot(doc, *m_source, pendingTexts());
    const core::LineRecord *source = nullptr;
    for (const auto *l : doc.lines())
        if (l->id == *m_source)
            source = l;
    if (!snapshot || !source)
        return;
    application::MacroDialogueLine probe;
    probe.comment = true;
    probe.effect = "template syl noblank notext";
    probe.style = std::string(source->style.begin(), source->style.end());
    for (const auto &v : variables()) {
        if (!probe.text.empty())
            probe.text += kValueSeparator;
        probe.text += std::string("$") + v.name;
    }
    for (auto &d : snapshot->dialogues)
        if (d.id != m_source->value)
            d = application::templatePlaceholder();
        else if (application::templateKindOf(*source))
            d.effect = "karaoke";
    snapshot->dialogues.push_back(probe);
    QPointer<TemplateEditorController> self = this;
    const core::LineId id = *m_source;
    m_running = true;
    m_templater->preview(*snapshot, [self, generation, id](application::KaraokeTemplaterPort::Preview p) {
        if (!self || generation != self->m_generation)
            return;
        self->m_running = false;
        self->m_wantValues = false;
        if (!p.result || self->m_source != id)
            return;
        const auto lines = application::templatePreviewLines(*p.result, id);
        if (lines.empty())
            return;
        const auto &written = lines.front().translation.empty() ? lines.front().text : lines.front().translation;
        const QStringList values = qs(written).split(QLatin1Char(kValueSeparator));
        self->m_values.clear();
        for (std::size_t k = 0; k < variables().size() && k < static_cast<std::size_t>(values.size()); ++k)
            self->m_values[QString::fromLatin1(variables()[k].name)] = values[static_cast<qsizetype>(k)];
        emit self->valuesChanged();
    });
}

QVariantList TemplateEditorController::completions(const QString &text, int cursor) const
{
    QVariantList out;
    cursor = std::clamp(cursor, 0, static_cast<int>(text.size()));
    int from = cursor;
    while (from > 0 && (text[from - 1].isLetterOrNumber() || text[from - 1] == QLatin1Char('_')))
        --from;
    const QString prefix = text.mid(from, cursor - from);
    if (from > 0 && text[from - 1] == QLatin1Char('$')) {
        for (const auto &v : variables()) {
            const QString name = QString::fromLatin1(v.name);
            if (!name.startsWith(prefix, Qt::CaseInsensitive))
                continue;
            out.append(QVariantMap{{QStringLiteral("name"), QLatin1Char('$') + name},
                                   {QStringLiteral("insert"), QLatin1Char('$') + name},
                                   {QStringLiteral("from"), from - 1},
                                   {QStringLiteral("help"), translated(v.help)},
                                   {QStringLiteral("value"), m_values.value(name).toString()}});
        }
        return out;
    }
    const bool code = currentIsCode();
    if (!code && text.left(from).count(QLatin1Char('!')) % 2 == 0)
        return out;
    const auto add = [&](const char *name, const char *insert, const char *help) {
        if (!QString::fromLatin1(name).startsWith(prefix))
            return;
        out.append(QVariantMap{{QStringLiteral("name"), QString::fromLatin1(name)},
                               {QStringLiteral("insert"), QString::fromUtf8(insert)},
                               {QStringLiteral("from"), from},
                               {QStringLiteral("help"), translated(help)},
                               {QStringLiteral("value"), QString()}});
    };
    const QString qualifier = qualifierBefore(text, from);
    if (qualifier == QLatin1String("ln") || qualifier.startsWith(QLatin1String("ln."))) {
        for (const auto &m : lnMembers())
            if (qualifier == QLatin1String(m.parent))
                add(m.name, m.insert, m.help);
        return out;
    }
    if (code)
        return out;
    for (const auto &f : functions())
        add(f.name, f.insert, f.help);
    const LnUse ln = lnUse();
    if (ln.loaded)
        add(kLn.name, kLn.insert, kLn.help);
    if (ln.initialised)
        for (const auto &f : lnShorthands())
            add(f.name, f.insert, f.help);
    return out;
}

TemplateEditorController::LnUse TemplateEditorController::lnUse() const
{
    LnUse use;
    if (const auto *doc = document())
        for (const auto *l : doc->lines()) {
            if (application::templateKindOf(*l) != application::TemplateKind::Code)
                continue;
            const auto text = std::u8string_view(l->text);
            use.loaded |= text.find(u8"ln.kara") != std::u8string_view::npos;
            use.initialised |= text.find(u8"ln.init(") != std::u8string_view::npos;
        }
    return use;
}

QVariantList TemplateEditorController::colourRuns(const QString &text) const
{
    QVariantList out;
    const auto runs = core::syntax::colourRuns(
        std::u16string_view(reinterpret_cast<const char16_t *>(text.utf16()), static_cast<std::size_t>(text.size())),
        currentIsCode() ? core::syntax::TextState::Code : core::syntax::TextState::Template);
    for (const auto &run : runs)
        out << static_cast<int>(run.start) << static_cast<int>(run.end) << static_cast<int>(run.role);
    return out;
}

QVariantMap TemplateEditorController::effectParts(const QString &effect) const
{
    const EffectWords w = splitEffect(stockEffectOf(effect));
    return {{QStringLiteral("kind"), w.kind.toLower()},
            {QStringLiteral("className"), w.classWords.isEmpty() ? QString() : w.classWords.front().toLower()},
            {QStringLiteral("name"), w.classWords.size() > 1 ? w.classWords[1] : QString()},
            {QStringLiteral("modifiers"), w.modifiers}};
}

QString TemplateEditorController::effectWithClass(const QString &effect, const QString &className) const
{
    EffectWords w = splitEffect(stockEffectOf(effect));
    if (w.kind.isEmpty())
        w.kind = QStringLiteral("template");
    const QString name = w.classWords.size() > 1 ? w.classWords[1] : QString();
    w.classWords.clear();
    w.otherClasses.clear();
    if (!className.isEmpty())
        w.classWords << className;
    if (!name.isEmpty() && (className == QLatin1String("line") || className == QLatin1String("pre-line")))
        w.classWords << name;
    return effectInMode(joinEffect(w));
}

QString TemplateEditorController::effectWithModifier(const QString &effect, const QString &word, bool on) const
{
    EffectWords w = splitEffect(stockEffectOf(effect));
    const QStringList given = word.split(QLatin1Char(' '), Qt::SkipEmptyParts);
    if (given.isEmpty())
        return effect;
    QStringList kept;
    for (qsizetype k = 0; k < w.modifiers.size(); ++k) {
        const bool argument = takesArgument(w.modifiers[k]) && k + 1 < w.modifiers.size();
        if (sameModifier(w.modifiers[k], given.front())) {
            k += argument;
            continue;
        }
        kept << w.modifiers[k];
        if (argument)
            kept << w.modifiers[++k];
    }
    w.modifiers = kept;
    if (on)
        w.modifiers << given;
    return effectInMode(joinEffect(w));
}

bool TemplateEditorController::hasModifier(const QString &effect, const QString &word) const
{
    const QStringList given = word.split(QLatin1Char(' '), Qt::SkipEmptyParts);
    const QStringList modifiers = splitEffect(effect).modifiers;
    for (qsizetype k = 0; !given.isEmpty() && k < modifiers.size(); ++k) {
        if (sameModifier(modifiers[k], given.front()))
            return true;
        if (takesArgument(modifiers[k]))
            ++k;
    }
    return false;
}

}
