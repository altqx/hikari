#pragma once

#include <QByteArray>
#include <QColor>
#include <QHash>
#include <QImage>
#include <QObject>
#include <QPointer>
#include <QQuickImageProvider>
#include <QQuickItem>
#include <QUrl>
#include <QWindow>
#include <QString>
#include <QStringList>
#include <QVariantList>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

#include <array>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <string_view>
#include <vector>

class QQmlEngine;
class QJSEngine;

namespace hikari::ui {

class SettingsStore;

namespace icons {

inline constexpr const char *kThemeSetting = "appearance.iconTheme";
inline constexpr const char *kBuiltinTheme = "hikarisub";

// A plugin's icon theme (#1222): <role>.svg for the roles it covers.
struct PluginIconTheme {
    QString id; // plugin:<plugin id>/<theme id>
    QString title;
    QString plugin; // the plugin's name
    QHash<QString, QByteArray> icons;
};
void installTheme(PluginIconTheme theme);
// Falls appearance.iconTheme back to hikarisub when it names the theme.
void uninstallTheme(const QString &id);
const std::vector<PluginIconTheme> &themes();
// Every shown plugin's own icons, by pluginIconRole.
void setOwnIcons(QHash<QString, QByteArray> icons);
// The role for an icon a plugin's manifest names: own:<id> becomes that plugin's own icon, anything else is a role.
QString pluginIconRole(const QString &plugin, const QString &icon);
void useSettings(SettingsStore *settings);
// Shows `id` instead of appearance.iconTheme until endPreview().
void preview(const QString &id);
void endPreview();
// Bumps when the icon theme or a plugin's icons change.
int generation();
void onChanged(QObject *context, std::function<void()> slot);

QString resourcePath(const QString &role);
QStringList roles();
bool exists(const QString &role);
QString label(const QString &role);
bool mirrors(const QString &role);
QByteArray source(const QString &role);
struct CacheStats {
    std::uint64_t hits = 0;
    std::uint64_t misses = 0;
    std::uint64_t renders = 0;
    std::uint64_t evictions = 0;
    std::size_t entries = 0;
    std::size_t bytes = 0;
};

QByteArray tint(const QByteArray &svg, const QColor &colour, const QColor &accent);
QImage render(const QString &role, QSize pixels, const QColor &colour, const QColor &accent, bool mirrored = false);
CacheStats cacheStats();
void clearCache();

}

class IconTheme : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
    Q_PROPERTY(QColor normal READ normal NOTIFY changed FINAL)
    Q_PROPERTY(QColor accent READ accent NOTIFY changed FINAL)
    Q_PROPERTY(QColor disabled READ disabled NOTIFY changed FINAL)
    Q_PROPERTY(QVariantList themes READ themes NOTIFY changed FINAL)
public:
    explicit IconTheme(QObject *parent);
    static IconTheme *create(QQmlEngine *engine, QJSEngine *js);

    QColor normal() const { return m_colours[0]; }
    QColor accent() const { return m_colours[1]; }
    QColor disabled() const { return m_colours[2]; }

    Q_INVOKABLE bool exists(const QString &role) const { return icons::exists(role); }
    Q_INVOKABLE bool mirrors(const QString &role) const { return icons::mirrors(role); }
    Q_INVOKABLE QString label(const QString &role) const { return icons::label(role); }
    Q_INVOKABLE QStringList roles() const { return icons::roles(); }
    QVariantList themes() const;
    Q_INVOKABLE QUrl image(const QString &role, const QColor &colour, const QColor &accent, bool mirrored) const;
    Q_INVOKABLE void setWindowIcon(QObject *window, const QString &role);

    static std::array<QColor, 3> colours();

signals:
    void changed();

private:
    void refresh();
    void applyWindowIcon(QWindow *window, const QString &role) const;

    std::array<QColor, 3> m_colours;
    QList<std::pair<QPointer<QWindow>, QString>> m_windows;
};

class IconImageProvider : public QQuickImageProvider {
public:
    static constexpr const char *kId = "hikari-icon";
    IconImageProvider();
    QImage requestImage(const QString &id, QSize *size, const QSize &requestedSize) override;
};

class TintedSvg : public QQuickItem {
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(QString iconRole READ iconRole WRITE setIconRole NOTIFY iconRoleChanged FINAL)
    Q_PROPERTY(QColor color READ color WRITE setColor NOTIFY colorChanged FINAL)
    Q_PROPERTY(QColor accentColor READ accentColor WRITE setAccentColor NOTIFY accentColorChanged FINAL)
    Q_PROPERTY(bool mirrored READ mirrored WRITE setMirrored NOTIFY mirroredChanged FINAL)
    Q_PROPERTY(bool valid READ valid NOTIFY iconRoleChanged FINAL)
public:
    explicit TintedSvg(QQuickItem *parent = nullptr);
    ~TintedSvg() override;

    QString iconRole() const { return m_role; }
    void setIconRole(const QString &role);
    QColor color() const { return m_colour; }
    void setColor(const QColor &colour);
    QColor accentColor() const { return m_accent; }
    void setAccentColor(const QColor &colour);
    bool mirrored() const { return m_mirrored; }
    void setMirrored(bool mirrored);
    bool valid() const { return icons::exists(m_role); }

signals:
    void iconRoleChanged();
    void colorChanged();
    void accentColorChanged();
    void mirroredChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *data) override;
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void itemChange(ItemChange change, const ItemChangeData &value) override;

private:
    QString m_role;
    QColor m_colour = Qt::black;
    QColor m_accent = Qt::black;
    bool m_mirrored = false;
};

}
