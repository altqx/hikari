#include "code_spans.h"

namespace hikari::ui {

namespace {

constexpr QChar kMark = u'`';

}

QString codeSpansRichText(const QString &text, const QColor &fill)
{
    const QString open = QStringLiteral("<span style=\"background-color:%1;\">&#8239;<span style=\"font-family:monospace;\">")
                             .arg(fill.name(QColor::HexRgb));
    const QString close = QStringLiteral("</span>&#8239;</span>");
    QString out;
    qsizetype from = 0;
    while (from < text.size()) {
        const qsizetype start = text.indexOf(kMark, from);
        const qsizetype end = start < 0 ? -1 : text.indexOf(kMark, start + 1);
        if (end < 0) {
            out += text.mid(from).toHtmlEscaped();
            break;
        }
        out += text.mid(from, start - from).toHtmlEscaped() + open + text.mid(start + 1, end - start - 1).toHtmlEscaped()
               + close;
        from = end + 1;
    }
    return out;
}

QString withoutCodeMarks(const QString &text)
{
    QString out = text;
    out.remove(kMark);
    return out;
}

}
