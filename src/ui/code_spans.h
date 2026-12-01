#pragma once

#include <QColor>
#include <QObject>
#include <QString>
#include <QtQml/qqmlregistration.h>

namespace hikari::ui {

// Catalogue text marks code between backticks, as the site's Node reference reads it.
// Rich text for a Label: the text escaped, each code span in monospace on `fill`, no backticks.
QString codeSpansRichText(const QString &text, const QColor &fill);
// The text with its backticks taken out, for screen readers.
QString withoutCodeMarks(const QString &text);

class CodeSpans : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

public:
    using QObject::QObject;
    Q_INVOKABLE QString richText(const QString &text, const QColor &fill) const { return codeSpansRichText(text, fill); }
    Q_INVOKABLE QString plain(const QString &text) const { return withoutCodeMarks(text); }
};

}
