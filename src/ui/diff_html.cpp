#include "diff_html.h"

#include "hikari/application/word_diff.h"
#include "theme.h"

#include <QColor>

#include <string_view>

namespace hikari::ui {

QString diffHtml(const QString &before, const QString &after)
{
    const auto view = [](const QString &text) {
        return std::u16string_view(reinterpret_cast<const char16_t *>(text.utf16()), std::size_t(text.size()));
    };
    const auto &roles = theme::current().roles;
    QColor fill = roles.success;
    fill.setAlphaF(0.22F);
    const QString added = QStringLiteral("<span style=\"background-color:%1\">").arg(fill.name(QColor::HexArgb));
    const QString removed = QStringLiteral("<s style=\"color:%1\">").arg(roles.danger.name());
    QString html;
    for (const application::DiffPart &part : application::wordDiff(view(before), view(after))) {
        const bool gone = part.kind == application::DiffPart::Kind::Removed;
        const QString run = (gone ? before : after).mid(qsizetype(part.start), qsizetype(part.length)).toHtmlEscaped();
        switch (part.kind) {
        case application::DiffPart::Kind::Same: html += run; break;
        case application::DiffPart::Kind::Removed: html += removed + run + QStringLiteral("</s>"); break;
        case application::DiffPart::Kind::Added: html += added + run + QStringLiteral("</span>"); break;
        }
    }
    return html;
}

}
