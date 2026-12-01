#pragma once

#include "hikari/core/snippet.h"

#include <QObject>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

#include <optional>

namespace hikari::ui {

// One field's walk through the tab stops of the snippet last put in it. Offsets are UTF-16, into the field's text.
class SnippetWalk : public QObject {
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(bool active READ active NOTIFY activeChanged)
public:
    explicit SnippetWalk(QObject *parent = nullptr);

    bool active() const { return m_walk.has_value(); }

    // {from, to} of the first stop, or empty when `insert`, put in `text` at `at`, has nothing to walk.
    Q_INVOKABLE QVariantMap begin(const QString &text, int at, const QString &insert);
    // {from, to} of the stop moved to; the walk ends on the last one.
    Q_INVOKABLE QVariantMap next();
    Q_INVOKABLE QVariantMap previous();
    // {text, caret} when the current stop's mirrors follow the edit, else empty.
    Q_INVOKABLE QVariantMap edited(const QString &text, int caret);
    Q_INVOKABLE void pressedAt(int position);
    Q_INVOKABLE void end();

signals:
    void activeChanged();

private:
    void set(std::optional<core::snippet::Walk> walk);

    std::optional<core::snippet::Walk> m_walk;
};

}
