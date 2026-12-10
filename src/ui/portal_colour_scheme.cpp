#include "portal_colour_scheme.h"

#include <QDBusArgument>
#include <QDBusError>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusServiceWatcher>
#include <QLoggingCategory>

namespace hikari::ui::theme {

Q_LOGGING_CATEGORY(lcPortalScheme, "hikari.theme")

namespace {

const QString kService = QStringLiteral("org.freedesktop.portal.Desktop");
const QString kPath = QStringLiteral("/org/freedesktop/portal/desktop");
const QString kSettings = QStringLiteral("org.freedesktop.portal.Settings");
const QString kNamespace = QStringLiteral("org.freedesktop.appearance");
const QString kKey = QStringLiteral("color-scheme");

// Read (portal version 1) wraps the value in one more variant than ReadOne.
QVariant unwrap(QVariant value)
{
    for (int depth = 0; depth < 3; ++depth) {
        if (value.metaType() == QMetaType::fromType<QDBusVariant>())
            value = value.value<QDBusVariant>().variant();
        else if (value.metaType() == QMetaType::fromType<QDBusArgument>())
            value = qdbus_cast<QDBusVariant>(value.value<QDBusArgument>()).variant();
        else
            break;
    }
    return value;
}

}

PortalColourScheme::PortalColourScheme(const QDBusConnection &bus, QObject *parent, Qt::ColorScheme initial)
    : QObject(parent), m_bus(bus), m_scheme(initial)
{
    if (!m_bus.isConnected()) {
        qCDebug(lcPortalScheme) << "no session bus: the portal's colour scheme is not read";
        return;
    }
    m_bus.connect(kService, kPath, kSettings, QStringLiteral("SettingChanged"), this,
                  SLOT(settingChanged(QString, QString, QDBusVariant)));
    m_watcher = new QDBusServiceWatcher(kService, m_bus, QDBusServiceWatcher::WatchForRegistration, this);
    connect(m_watcher, &QDBusServiceWatcher::serviceRegistered, this, [this] {
        if (m_resolved || m_signalled) {
            stopWatching();
            return;
        }
        qCDebug(lcPortalScheme) << "portal took its name: read again";
        readAsync(QStringLiteral("ReadOne"));
    });
    readAsync(QStringLiteral("ReadOne"));
}

void PortalColourScheme::readAsync(const QString &method)
{
    auto read = QDBusMessage::createMethodCall(kService, kPath, kSettings, method);
    read << kNamespace << kKey;
    auto *watcher = new QDBusPendingCallWatcher(m_bus.asyncCall(read), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this, watcher, method] {
        watcher->deleteLater();
        const QDBusMessage reply = watcher->reply();
        if (reply.type() == QDBusMessage::ReplyMessage && !reply.arguments().isEmpty()) {
            m_resolved = true;
            stopWatching();
            const Qt::ColorScheme scheme = fromValue(reply.arguments().first());
            qCDebug(lcPortalScheme) << "portal colour scheme" << scheme << "from" << method;
            if (!m_signalled)
                set(scheme);
            return;
        }
        // xdg-desktop-portal before 1.15 has no ReadOne.
        if (method == QLatin1String("ReadOne") && reply.type() == QDBusMessage::ErrorMessage
            && reply.errorName() == QLatin1String("org.freedesktop.DBus.Error.UnknownMethod")) {
            readAsync(QStringLiteral("Read"));
            return;
        }
        qCDebug(lcPortalScheme) << "portal" << method << "failed:" << reply.errorName() << reply.errorMessage();
    });
}

void PortalColourScheme::stopWatching()
{
    if (!m_watcher)
        return;
    m_watcher->deleteLater();
    m_watcher = nullptr;
}

Qt::ColorScheme PortalColourScheme::fromValue(const QVariant &value)
{
    const QVariant inner = unwrap(value);
    const int type = inner.metaType().id();
    if (type != QMetaType::UInt && type != QMetaType::Int)
        return Qt::ColorScheme::Unknown;
    switch (inner.toUInt()) {
    case 1:
        return Qt::ColorScheme::Dark;
    case 2:
        return Qt::ColorScheme::Light;
    default:
        return Qt::ColorScheme::Unknown;
    }
}

void PortalColourScheme::settingChanged(const QString &nameSpace, const QString &key, const QDBusVariant &value)
{
    if (nameSpace != kNamespace || key != kKey)
        return;
    m_signalled = true;
    stopWatching();
    qCDebug(lcPortalScheme) << "portal colour scheme changed:" << value.variant();
    set(fromValue(value.variant()));
}

void PortalColourScheme::set(Qt::ColorScheme scheme)
{
    if (scheme == m_scheme)
        return;
    m_scheme = scheme;
    emit changed();
}

}
