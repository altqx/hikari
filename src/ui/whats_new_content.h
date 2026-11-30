#pragma once

#include <QObject>
#include <QString>
#include <QStringList>
#include <QUrl>
#include <QVariantList>
#include <QtQml/qqmlregistration.h>

namespace hikari::ui {

// The Home page's What's New card, built into the app as whats-new/<version>.toml (docs/ux/home-page.md).
class WhatsNewContent : public QObject {
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(QString version READ version WRITE setVersion NOTIFY changed)
    Q_PROPERTY(QString folder READ folder WRITE setFolder NOTIFY changed)
    Q_PROPERTY(QString caption READ caption NOTIFY changed)
    Q_PROPERTY(QUrl picture READ picture NOTIFY changed)
    Q_PROPERTY(QString credit READ credit NOTIFY changed)
    // {icon, name, text}, at most four, in the file's order; empty when no file applies.
    Q_PROPERTY(QVariantList items READ items NOTIFY changed)

public:
    static constexpr int kMaxItems = 4;
    static inline const QString kBuiltIn = QStringLiteral(":/hikari/ui/whats-new");

    explicit WhatsNewContent(QObject *parent = nullptr);

    QString version() const { return m_version; }
    void setVersion(const QString &version);
    QString folder() const { return m_folder; }
    void setFolder(const QString &folder);
    QString caption() const { return m_caption; }
    QUrl picture() const { return m_picture; }
    QString credit() const { return m_credit; }
    QVariantList items() const { return m_items; }

    // The file for `version`: its own, else the newest older one; empty when there is none.
    static QString fileFor(const QString &folder, const QString &version);
    // The captions, names and texts of every file in `folder`, untranslated.
    static QStringList sourceTexts(const QString &folder);
    // sourceTexts(folder) that no QT_TRANSLATE_NOOP in whats_new_content.cpp carries.
    static QStringList untranslatedTexts(const QString &folder);

signals:
    void changed();

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void read();

    QString m_version;
    QString m_folder = kBuiltIn;
    QString m_caption;
    QUrl m_picture;
    QString m_credit;
    QVariantList m_items;
};

}
