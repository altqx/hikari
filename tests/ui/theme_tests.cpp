#include "settings_store.h"
#include "theme.h"

#include "hikari/application/audio_display.h"
#include "hikari/core/editor_syntax.h"

#include <QAccessible>
#include <QDir>
#include <QFile>
#include <QFont>
#include <QGuiApplication>
#include <QImage>
#include <QPainter>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QScopeGuard>
#include <QStyleHints>
#include <QTextStream>
#include <QWindow>
#include <QtQml/qqmlextensionplugin.h>
#include <QtTest>

#include <cmath>
#include <functional>
#include <optional>
#include <set>
#include <utility>

#ifdef HIKARI_COLOUR_SCHEME_PORTAL
#include "portal_colour_scheme.h"

#include <QDBusConnection>
#include <QDBusContext>
#include <QDBusMessage>
#include <QDBusVariant>
#include <QProcess>
#include <QStandardPaths>
#include <QTemporaryDir>
#include <QThread>

#include <atomic>
#endif

Q_IMPORT_QML_PLUGIN(Hikari_UiPlugin)

using namespace hikari;
using ui::theme::Code;
using ui::theme::contrastRatio;

namespace {

QColor hex(QRgb rgb)
{
    return QColor::fromRgb(rgb);
}

ui::theme::Roles roles(Code code, const ui::theme::Choice &choice = {})
{
    return ui::theme::resolve(code, choice);
}

std::array<QColor, 4> surfaces(const ui::theme::Roles &r)
{
    return {r.background, r.panel, r.raised, r.field};
}

double lowest(const QColor &colour, const ui::theme::Roles &r)
{
    double out = 21;
    for (const QColor &s : surfaces(r))
        out = std::min(out, contrastRatio(colour, s));
    return out;
}

QString name(const QColor &c)
{
    return c.name(QColor::HexRgb).toUpper();
}


#ifdef HIKARI_COLOUR_SCHEME_PORTAL
// xdg-desktop-portal's Settings: ReadOne (interface version 2) and SettingChanged.
class FakeSettingsPortal : public QObject {
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.freedesktop.portal.Settings")
public:
    QVariant colourScheme = QVariant::fromValue(quint32(1));
    std::atomic<int> reads = 0;
    void change(quint32 value, const QString &nameSpace = QStringLiteral("org.freedesktop.appearance"),
                const QString &key = QStringLiteral("color-scheme"))
    {
        // QtDBus relays a signal emitted on the object's own thread only.
        if (QThread::currentThread() != thread()) {
            QMetaObject::invokeMethod(this, [=, this] { change(value, nameSpace, key); }, Qt::BlockingQueuedConnection);
            return;
        }
        if (nameSpace == QLatin1String("org.freedesktop.appearance") && key == QLatin1String("color-scheme"))
            colourScheme = QVariant::fromValue(value);
        emit SettingChanged(nameSpace, key, QDBusVariant(QVariant::fromValue(value)));
    }
public slots:
    QDBusVariant ReadOne(const QString &nameSpace, const QString &key)
    {
        ++reads;
        if (nameSpace == QLatin1String("org.freedesktop.appearance") && key == QLatin1String("color-scheme"))
            return QDBusVariant(colourScheme);
        return QDBusVariant(QVariant());
    }
signals:
    void SettingChanged(const QString &nameSpace, const QString &key, const QDBusVariant &value);
};

// A portal older than ReadOne: Read wraps the value in a second variant.
class FakeOldSettingsPortal : public QObject {
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.freedesktop.portal.Settings")
public slots:
    QDBusVariant Read(const QString &, const QString &)
    {
        return QDBusVariant(QVariant::fromValue(QDBusVariant(QVariant::fromValue(quint32(2)))));
    }
};

class FakeSlowSettingsPortal : public QObject, protected QDBusContext {
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.freedesktop.portal.Settings")
public slots:
    QDBusVariant ReadOne(const QString &, const QString &)
    {
        setDelayedReply(true);
        const QDBusMessage reply =
            message().createReply(QVariant::fromValue(QDBusVariant(QVariant::fromValue(quint32(2)))));
        QTimer::singleShot(1500, this, [bus = connection(), reply] { bus.send(reply); });
        return {};
    }
};

// No service directories, so dbus-daemon never starts a real portal.
struct PrivateBus {
    QTemporaryDir dir;
    QProcess daemon;
    QString address;
    bool start()
    {
        const QString program = QStandardPaths::findExecutable(QStringLiteral("dbus-daemon"));
        if (program.isEmpty())
            return false;
        const QString config = dir.filePath(QStringLiteral("bus.conf"));
        QFile f(config);
        if (!f.open(QIODevice::WriteOnly))
            return false;
        f.write("<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\"\n"
                " \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n"
                "<busconfig><type>session</type><listen>unix:dir=" + dir.path().toUtf8() + "</listen>"
                "<policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>"
                "<allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n");
        f.close();
        daemon.start(program, {QStringLiteral("--config-file=") + config, QStringLiteral("--nofork"),
                               QStringLiteral("--print-address=1")});
        if (!daemon.waitForStarted() || !daemon.waitForReadyRead(5000))
            return false;
        address = QString::fromUtf8(daemon.readLine()).trimmed();
        return !address.isEmpty();
    }
    ~PrivateBus()
    {
        for (const char *name : {"k2-portal-server", "k2-portal-client", "k2-portal-client2"})
            QDBusConnection::disconnectFromBus(QLatin1String(name));
        daemon.kill();
        daemon.waitForFinished();
    }
};
#endif

}

class ThemeTests : public QObject {
    Q_OBJECT

private slots:
    void aPluginThemeIsChosenAndFallsBackWhenItGoes()
    {
        const QString dawn = QStringLiteral("plugin:com.example.looks/dawn");
        ui::SettingsStore store;
        ui::theme::useSettings(&store);
        store.setValue(QLatin1String(ui::theme::kFollowSystemSetting), false);
        ui::theme::install({dawn, QStringLiteral("Dawn"), QStringLiteral("Looks"), ui::theme::find(QStringLiteral("light"))->file});
        store.setValue(QLatin1String(ui::theme::kThemeSetting), dawn);
        store.setValue(QLatin1String(ui::theme::kPairSettings[0]), dawn);
        QCOMPARE(ui::theme::current().id, dawn);
        ui::Theme singleton;
        const QVariantList listed = singleton.property("themeList").toList();
        QCOMPARE(listed.last().toMap().value(QStringLiteral("plugin")).toString(), QStringLiteral("Looks"));

        ui::theme::uninstall(dawn);
        QCOMPARE(store.value(QLatin1String(ui::theme::kThemeSetting)).toString(), QStringLiteral("light"));
        QCOMPARE(store.value(QLatin1String(ui::theme::kPairSettings[0])).toString(), QStringLiteral("light"));
        QCOMPARE(ui::theme::current().id, QStringLiteral("light"));
        QVERIFY(!ui::theme::find(dawn));

        const QString night = QStringLiteral("plugin:com.example.looks/night");
        store.setValue(QLatin1String(ui::theme::kPairSettings[1]), night);
        ui::theme::fallBackFrom(night, ui::theme::Type::Dark);
        QCOMPARE(store.value(QLatin1String(ui::theme::kPairSettings[1])).toString(), QStringLiteral("dark"));
        ui::theme::useSettings(nullptr);
    }

    void reinstallingIdenticalPluginThemesEmitsNoChange()
    {
        const QStringList ids{QStringLiteral("plugin:com.example.looks/one"),
                              QStringLiteral("plugin:com.example.looks/two"),
                              QStringLiteral("plugin:com.example.looks/three")};
        const auto darkFile = ui::theme::find(QStringLiteral("dark"))->file;
        ui::SettingsStore store;
        ui::theme::useSettings(&store);
        store.setValue(QLatin1String(ui::theme::kFollowSystemSetting), false);
        for (const QString &id : ids)
            ui::theme::install({id, id, QStringLiteral("Looks"), darkFile});

        QObject guard;
        int changedCount = 0;
        ui::theme::onChanged(&guard, [&] { ++changedCount; });
        struct PaletteSpy : QObject {
            int count = 0;
            bool eventFilter(QObject *, QEvent *event) override
            {
                if (event->type() == QEvent::ApplicationPaletteChange)
                    ++count;
                return false;
            }
        } paletteSpy;
        qApp->installEventFilter(&paletteSpy);

        for (const QString &id : ids)
            ui::theme::install({id, id, QStringLiteral("Looks"), darkFile});

        const int changes = changedCount;
        const int palettes = paletteSpy.count;
        qApp->removeEventFilter(&paletteSpy);
        for (const QString &id : ids)
            ui::theme::uninstall(id);
        ui::theme::useSettings(nullptr);

        QCOMPARE(changes, 0);
        QCOMPARE(palettes, 0);
    }

    void initTestCase()
    {
        // Qt Quick Controls take a style only before any engine loads them.
        ui::theme::chooseControlsStyle();
    }

    void init()
    {
        ui::theme::useSettings(nullptr);
        ui::theme::endPreview();
        ui::theme::forceSystemScheme(Qt::ColorScheme::Unknown);
    }

    void rolesAreTheSpecTokens()
    {
        const auto dark = roles(Code::Dark);
        QCOMPARE(surfaces(dark), (std::array{hex(0x181B20), hex(0x1E2127), hex(0x2A2E35), hex(0x15171B)}));
        QCOMPARE(dark.text, hex(0xE4E7EB));
        QCOMPARE(dark.muted, hex(0xA0A8B2));
        QCOMPARE(dark.line, hex(0x2C3037));
        QCOMPARE(dark.accent, hex(0x9CDBC9));
        QCOMPARE(dark.onAccent, hex(0x102C24));
        QCOMPARE(dark.select, hex(0x304C47));
        QCOMPARE(dark.focus, dark.text);
        QCOMPARE(dark.danger, hex(0xFFADAD));
        const auto light = roles(Code::Light);
        QCOMPARE(surfaces(light), (std::array{hex(0xEEF0F3), hex(0xFFFFFF), hex(0xEEF0F3), hex(0xFFFFFF)}));
        QCOMPARE(light.text, hex(0x1E2329));
        QCOMPARE(light.muted, hex(0x56616C));
        QCOMPARE(light.line, hex(0xDCE0E5));
        QCOMPARE(light.accent, hex(0x145C4C));
        QCOMPARE(light.onAccent, hex(0xFFFFFF));
        QCOMPARE(light.select, hex(0xD6EBE4));
        QCOMPARE(light.focus, light.text);
        QCOMPARE(light.danger, hex(0xA51F31));
        const auto black = roles(Code::HighContrastBlack, ui::theme::choiceFrom([](const char *) { return QVariant(); }));
        QCOMPARE(surfaces(black), (std::array{hex(0x000000), hex(0x080808), hex(0x151515), hex(0x000000)}));
        QCOMPARE(black.text, hex(0xFFFFFF));
        QCOMPARE(black.muted, hex(0xEEEEEE));
        QCOMPARE(black.line, hex(0xFFFFFF));
        QCOMPARE(black.accent, hex(0xFFFF00));
        QCOMPARE(black.onAccent, hex(0x000000));
        QCOMPARE(black.select, hex(0x253F60));
        QCOMPARE(black.focus, black.text);
        QCOMPARE(black.danger, hex(0xFFADAD));
        QCOMPARE(light.success, hex(0x008000));
        QCOMPARE(dark.success, hex(0x4DBA4D));
        QCOMPARE(light.control, hex(0x7A838D));
        QCOMPARE(dark.control, hex(0x757E89));
        QCOMPARE(dark.hover, QColor::fromRgba(0x0FE4E7EB));
        QCOMPARE(dark.pressed, QColor::fromRgba(0x1EE4E7EB));
        QCOMPARE(light.hover, QColor::fromRgba(0x0D1E2329));
        QCOMPARE(black.hover, QColor::fromRgba(0x1FFFFFFF));
        QCOMPARE(black.control, black.line);
        for (const auto code : ui::theme::kCodes) {
            const auto r = roles(code, ui::theme::choiceFrom([](const char *) { return QVariant(); }));
            for (std::size_t i = 0; i < ui::theme::kRoleNames.size(); ++i)
                QVERIFY2(ui::theme::role(r, i).isValid(), ui::theme::kRoleNames[i]);
        }
    }

    void tintFillsAreTheRoleAtTheirAlphaExceptInHighContrast()
    {
        const auto defaults = ui::theme::choiceFrom([](const char *) { return QVariant(); });
        const auto state = [&](Code code) {
            ui::theme::State s;
            s.id = ui::theme::codeName(code);
            s.type = ui::theme::typeOf(s.id);
            s.roles = roles(code, defaults);
            return s;
        };
        const auto dark = state(Code::Dark);
        QColor tint = dark.roles.danger;
        tint.setAlphaF(0.18F);
        QCOMPARE(ui::theme::tintFill(dark, dark.roles.danger, 0.18F), tint);
        const auto light = state(Code::Light);
        tint = light.roles.success;
        tint.setAlphaF(0.14F);
        QCOMPARE(ui::theme::tintFill(light, light.roles.success, 0.14F), tint);
        for (const Code code : {Code::HighContrastBlack, Code::HighContrastWhite}) {
            const auto contrast = state(code);
            QCOMPARE(ui::theme::tintFill(contrast, contrast.roles.danger, 0.18F), contrast.roles.panel);
            QCOMPARE(ui::theme::tintFill(contrast, contrast.roles.success, 0.14F), contrast.roles.panel);
        }
    }

    void rolesMeetContrast()
    {
        const auto defaults = ui::theme::choiceFrom([](const char *) { return QVariant(); });
        for (const auto code : ui::theme::kCodes) {
            const auto r = roles(code, defaults);
            const QString theme = ui::theme::codeName(code);
            const bool hc = ui::theme::isHighContrast(code);
            const double textMinimum = hc ? 7.0 : 4.5;
            for (const auto &[role, colour] : {std::pair{"text", r.text}, std::pair{"muted", r.muted},
                                               std::pair{"danger", r.danger}, std::pair{"warning", r.warning}})
                QVERIFY2(lowest(colour, r) >= textMinimum, qPrintable(theme + QLatin1Char(' ') + QLatin1String(role)));
            QVERIFY2(lowest(r.accent, r) >= (hc ? 7.0 : 4.5), qPrintable(theme));
            QVERIFY2(lowest(r.focus, r) >= 3.0, qPrintable(theme));
            QVERIFY2(lowest(r.disabled, r) >= 3.0, qPrintable(theme));
            QVERIFY2(lowest(r.control, r) >= 3.0, qPrintable(theme + QStringLiteral(" control")));
            if (code != Code::Light)
                QVERIFY2(lowest(r.success, r) >= textMinimum, qPrintable(theme + QStringLiteral(" success")));
            QVERIFY2(contrastRatio(r.onAccent, r.accent) >= textMinimum, qPrintable(theme));
            QVERIFY2(contrastRatio(r.text, r.select) >= textMinimum, qPrintable(theme));
            QVERIFY2(contrastRatio(r.disabled, r.text) >= 2.0, qPrintable(theme));
            if (hc) {
                QVERIFY2(lowest(r.success, r) >= 7.0, qPrintable(theme));
                QVERIFY2(lowest(r.line, r) >= 7.0, qPrintable(theme));
            }
        }
    }

    void focusIsTheTextColour()
    {
        const auto check = [](const ui::theme::Roles &r, const QString &what) {
            QVERIFY2(r.focus == r.text, qPrintable(what + QStringLiteral(": focus ") + name(r.focus)));
            QVERIFY2(r.focus != r.accent, qPrintable(what));
            QVERIFY2(r.focus != r.select, qPrintable(what));
            QVERIFY2(contrastRatio(r.focus, r.select) >= 4.5, qPrintable(what));
            QVERIFY2(lowest(r.focus, r) >= 4.5, qPrintable(what));
        };
        const auto defaults = ui::theme::choiceFrom([](const char *) { return QVariant(); });
        for (const auto code : ui::theme::kCodes)
            check(roles(code, defaults), ui::theme::codeName(code));
        for (const bool dark : {false, true})
            for (const auto &a : ui::theme::accents(dark)) {
                ui::theme::Choice choice;
                choice.accents = {(dark ? QStringLiteral("dark=") : QStringLiteral("light=")) + a.key};
                check(roles(dark ? Code::Dark : Code::Light, choice),
                      QLatin1String(dark ? "dark " : "light ") + a.key);
            }
        const QVariantMap picks{{QStringLiteral("appearance.colours"),
                                 QStringList{QStringLiteral("highContrastBlack/text=#FFD000"),
                                             QStringLiteral("highContrastWhite/text=#300060")}}};
        const auto picked = ui::theme::choiceFrom([&](const char *id) { return picks.value(QLatin1String(id)); });
        QCOMPARE(roles(Code::HighContrastBlack, picked).focus, hex(0xFFD000));
        QCOMPARE(roles(Code::HighContrastWhite, picked).focus, hex(0x300060));
    }

    void accentPresetsMeetContrast()
    {
        const QStringList keys{"red", "orange", "gold", "green", "blue", "purple", "pink"};
        for (const bool dark : {false, true}) {
            const auto list = ui::theme::accents(dark);
            QCOMPARE(list.size(), std::size_t(7));
            QStringList seen;
            for (const auto &a : list)
                seen << a.key;
            QCOMPARE(seen, keys);
            QCOMPARE(list[3].key, QLatin1String(ui::theme::kDefaultAccent));
            const Code code = dark ? Code::Dark : Code::Light;
            for (const auto &a : list) {
                ui::theme::Choice choice;
                choice.accents = {(dark ? QStringLiteral("dark=") : QStringLiteral("light=")) + a.key};
                const auto r = roles(code, choice);
                const QString what = QLatin1String(dark ? "dark " : "light ") + a.key;
                QCOMPARE(r.accent, a.accent);
                QCOMPARE(r.select, a.select);
                QVERIFY2(lowest(a.accent, r) >= 4.5, qPrintable(what));
                QVERIFY2(contrastRatio(a.onAccent, a.accent) >= 4.5, qPrintable(what));
                QVERIFY2(contrastRatio(r.text, a.select) >= 4.5, qPrintable(what));
                QVERIFY2(contrastRatio(a.select, r.panel) < 2.0, qPrintable(what));
                QCOMPARE(r.text, roles(code).text);
                QCOMPARE(surfaces(r), surfaces(roles(code)));
            }
        }
        QCOMPARE(ui::theme::accent(false, QStringLiteral("green")).accent, hex(0x145C4C));
        QCOMPARE(ui::theme::accent(true, QStringLiteral("green")).accent, hex(0x9CDBC9));
        QCOMPARE(ui::theme::accent(true, QStringLiteral("teal")).key, QStringLiteral("green"));
    }

    void eachModeKeepsItsAccent()
    {
        ui::theme::Choice choice;
        choice.accents = {QStringLiteral("light=blue"), QStringLiteral("dark=pink")};
        QCOMPARE(roles(Code::Light, choice).accent, ui::theme::accent(false, QStringLiteral("blue")).accent);
        QCOMPARE(roles(Code::Dark, choice).accent, ui::theme::accent(true, QStringLiteral("pink")).accent);
        QCOMPARE(roles(Code::HighContrastBlack, choice).accent, hex(0xFFFF00));
        QCOMPARE(roles(Code::HighContrastWhite, choice).accent, hex(0x0037B3));
    }

    void followingTheSystemSwitchesLightAndDarkOnly()
    {
        using S = Qt::ColorScheme;
        const auto shown = [](Code chosen, bool follow, S scheme) {
            ui::theme::Choice choice;
            choice.theme = ui::theme::codeName(chosen);
            choice.followSystem = follow;
            return *ui::theme::codeFromName(ui::theme::effective(choice, scheme));
        };
        QCOMPARE(shown(Code::Dark, true, S::Light), Code::Light);
        QCOMPARE(shown(Code::Light, true, S::Dark), Code::Dark);
        QCOMPARE(shown(Code::Light, true, S::Light), Code::Light);
        QCOMPARE(shown(Code::HighContrastBlack, true, S::Light), Code::HighContrastWhite);
        QCOMPARE(shown(Code::HighContrastWhite, true, S::Dark), Code::HighContrastBlack);
        QCOMPARE(shown(Code::Dark, true, S::Unknown), Code::Dark);
        QCOMPARE(shown(Code::Dark, false, S::Light), Code::Dark);
        QCOMPARE(shown(Code::HighContrastBlack, false, S::Light), Code::HighContrastBlack);
        ui::SettingsStore store;
        ui::theme::useSettings(&store);
        int changes = 0;
        QObject context;
        ui::theme::onChanged(&context, [&] { ++changes; });
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        ui::theme::forceSystemScheme(S::Light);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));
        QCOMPARE(changes, 1);
        ui::theme::forceSystemScheme(S::Dark);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        QCOMPARE(changes, 2);
        store.setValue(QLatin1String(ui::theme::kFollowSystemSetting), false);
        ui::theme::forceSystemScheme(S::Light);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        ui::theme::useSettings(nullptr);
    }

    void followingTheSystemReadsTheSettingsPortal()
    {
#ifndef HIKARI_COLOUR_SCHEME_PORTAL
        QSKIP("the XDG settings portal is read on Linux only");
#else
        using S = Qt::ColorScheme;
        using ui::theme::PortalColourScheme;
        QCOMPARE(PortalColourScheme::fromValue(QVariant::fromValue(quint32(0))), S::Unknown);
        QCOMPARE(PortalColourScheme::fromValue(QVariant::fromValue(quint32(1))), S::Dark);
        QCOMPARE(PortalColourScheme::fromValue(QVariant::fromValue(quint32(2))), S::Light);
        QCOMPARE(PortalColourScheme::fromValue(QVariant::fromValue(quint32(3))), S::Unknown);
        QCOMPARE(PortalColourScheme::fromValue(QVariant(QStringLiteral("1"))), S::Unknown);
        QCOMPARE(PortalColourScheme::fromValue(QVariant::fromValue(QDBusVariant(QVariant::fromValue(quint32(2))))), S::Light);

        PrivateBus bus;
        if (!bus.start())
            QSKIP("dbus-daemon is not installed");
        QDBusConnection server = QDBusConnection::connectToBus(bus.address, QStringLiteral("k2-portal-server"));
        QDBusConnection client = QDBusConnection::connectToBus(bus.address, QStringLiteral("k2-portal-client"));
        QVERIFY(server.isConnected() && client.isConnected());
        const QString path = QStringLiteral("/org/freedesktop/portal/desktop");
        const QString service = QStringLiteral("org.freedesktop.portal.Desktop");

        {
            PortalColourScheme none(client);
            QCOMPARE(none.scheme(), S::Unknown);
        }

        // The fake answers on its own thread: the reader's blocking call holds this one.
        QThread portalThread;
        portalThread.start();
        QList<QObject *> fakes;
        auto stop = qScopeGuard([&] {
            server.unregisterObject(path);
            for (QObject *fake : std::as_const(fakes))
                QMetaObject::invokeMethod(fake, [fake] { delete fake; }, Qt::BlockingQueuedConnection);
            portalThread.quit();
            portalThread.wait();
        });
        auto *fake = new FakeSettingsPortal;
        fake->moveToThread(&portalThread);
        fakes << fake;
        FakeSettingsPortal &portal = *fake;
        // QtDBus makes the signal relay a child of the object, so register it on the object's thread.
        const auto registerOnItsThread = [&](QObject *object, QDBusConnection::RegisterOptions options) {
            bool registered = false;
            QMetaObject::invokeMethod(
                object, [&] { registered = server.registerObject(path, object, options); }, Qt::BlockingQueuedConnection);
            return registered;
        };
        PortalColourScheme early(client);
        QCOMPARE(early.scheme(), S::Unknown);
        QVERIFY(registerOnItsThread(&portal, QDBusConnection::ExportAllSlots | QDBusConnection::ExportAllSignals));
        QVERIFY(server.registerService(service));
        QTRY_COMPARE(early.scheme(), S::Dark);
        QCOMPARE(portal.reads.load(), 1);
        PortalColourScheme scheme(client);
        QTRY_COMPARE(scheme.scheme(), S::Dark);
        QCOMPARE(portal.reads.load(), 2);

        // The offscreen platform theme, like the generic one, reports no colour scheme.
        ui::theme::forceSystemScheme(std::nullopt);
        if (QGuiApplication::styleHints()->colorScheme() != S::Unknown)
            QSKIP("this platform's theme reports a colour scheme of its own");
        ui::SettingsStore store;
        ui::theme::useSettings(&store);
        ui::theme::followPortal(&scheme);
        auto restore = qScopeGuard([] {
            ui::theme::followPortal(nullptr);
            ui::theme::forcePlatformScheme(std::nullopt);
            ui::theme::useSettings(nullptr);
            ui::theme::forceSystemScheme(Qt::ColorScheme::Unknown);
        });
        QVERIFY(ui::theme::systemScheme() == S::Dark);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        int changes = 0;
        QObject context;
        ui::theme::onChanged(&context, [&] { ++changes; });

        // The portal's color-scheme: 1 prefer-dark, 2 prefer-light, 0 no preference.
        portal.change(2);
        QTRY_COMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));
        QCOMPARE(changes, 1);
        portal.change(1);
        QTRY_COMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        portal.change(2);
        QTRY_COMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));
        QCOMPARE(changes, 3);
        portal.change(1, QStringLiteral("org.gnome.desktop.interface"), QStringLiteral("color-scheme"));
        portal.change(1, QStringLiteral("org.freedesktop.appearance"), QStringLiteral("accent-color"));
        QTest::qWait(100);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));
        portal.change(0);
        QTRY_COMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        portal.change(2);
        QTRY_COMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));

        ui::theme::forcePlatformScheme(S::Dark);
        QCOMPARE(ui::theme::systemScheme(), S::Dark);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        ui::theme::forcePlatformScheme(S::Unknown);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));
        ui::theme::forcePlatformScheme(std::nullopt);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));

        store.setValue(QLatin1String(ui::theme::kThemeSetting), ui::theme::codeName(Code::HighContrastBlack));
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::HighContrastWhite));
        store.setValue(QLatin1String(ui::theme::kThemeSetting), ui::theme::codeName(Code::Dark));
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));

        store.setValue(QLatin1String(ui::theme::kFollowSystemSetting), false);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        portal.change(1);
        portal.change(2);
        QTest::qWait(100);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        store.setValue(QLatin1String(ui::theme::kFollowSystemSetting), true);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));

        ui::theme::followPortal(nullptr);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));

        server.unregisterObject(path);
        auto *old = new FakeOldSettingsPortal;
        old->moveToThread(&portalThread);
        fakes << old;
        QVERIFY(registerOnItsThread(old, QDBusConnection::ExportAllSlots));
        QDBusConnection client2 = QDBusConnection::connectToBus(bus.address, QStringLiteral("k2-portal-client2"));
        PortalColourScheme oldScheme(client2);
        QTRY_COMPARE(oldScheme.scheme(), S::Light);

        server.unregisterObject(path);
        auto *slow = new FakeSlowSettingsPortal;
        slow->moveToThread(&portalThread);
        fakes << slow;
        QVERIFY(registerOnItsThread(slow, QDBusConnection::ExportAllSlots));
        PortalColourScheme late(client2);
        QCOMPARE(late.scheme(), S::Unknown);
        ui::theme::followPortal(&late);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        QTRY_COMPARE_WITH_TIMEOUT(late.scheme(), S::Light, 5000);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));
        ui::theme::followPortal(nullptr);
#endif
    }

    void portalReadDoesNotBlockTheGuiThread()
    {
#ifndef HIKARI_COLOUR_SCHEME_PORTAL
        QSKIP("the XDG settings portal is read on Linux only");
#else
        using S = Qt::ColorScheme;
        using ui::theme::PortalColourScheme;
        PrivateBus bus;
        if (!bus.start())
            QSKIP("dbus-daemon is not installed");
        QDBusConnection server = QDBusConnection::connectToBus(bus.address, QStringLiteral("k2-portal-server"));
        QDBusConnection client = QDBusConnection::connectToBus(bus.address, QStringLiteral("k2-portal-client"));
        QVERIFY(server.isConnected() && client.isConnected());
        const QString path = QStringLiteral("/org/freedesktop/portal/desktop");
        const QString service = QStringLiteral("org.freedesktop.portal.Desktop");

        QThread portalThread;
        portalThread.start();
        auto *slow = new FakeSlowSettingsPortal;
        slow->moveToThread(&portalThread);
        auto stop = qScopeGuard([&] {
            server.unregisterObject(path);
            QMetaObject::invokeMethod(slow, [slow] { delete slow; }, Qt::BlockingQueuedConnection);
            portalThread.quit();
            portalThread.wait();
        });
        bool registered = false;
        QMetaObject::invokeMethod(
            slow, [&] { registered = server.registerObject(path, slow, QDBusConnection::ExportAllSlots); },
            Qt::BlockingQueuedConnection);
        QVERIFY(registered);
        QVERIFY(server.registerService(service));

        QElapsedTimer elapsed;
        elapsed.start();
        PortalColourScheme late(client);
        const qint64 constructMs = elapsed.elapsed();
        QVERIFY2(constructMs < 200, qPrintable(QStringLiteral("PortalColourScheme blocked for %1 ms").arg(constructMs)));
        QCOMPARE(late.scheme(), S::Unknown);
        QTRY_COMPARE_WITH_TIMEOUT(late.scheme(), S::Light, 5000);
#endif
    }

    void portalIsSkippedWhenNotFollowingSystemAndUsesCachedScheme()
    {
#ifndef HIKARI_COLOUR_SCHEME_PORTAL
        QSKIP("the XDG settings portal is read on Linux only");
#else
        using S = Qt::ColorScheme;
        using ui::theme::PortalColourScheme;
        PrivateBus bus;
        if (!bus.start())
            QSKIP("dbus-daemon is not installed");
        QDBusConnection server = QDBusConnection::connectToBus(bus.address, QStringLiteral("k2-portal-server"));
        QDBusConnection client = QDBusConnection::connectToBus(bus.address, QStringLiteral("k2-portal-client"));
        QVERIFY(server.isConnected() && client.isConnected());
        const QString path = QStringLiteral("/org/freedesktop/portal/desktop");
        const QString service = QStringLiteral("org.freedesktop.portal.Desktop");

        QThread portalThread;
        portalThread.start();
        auto *fake = new FakeSettingsPortal;
        fake->colourScheme = QVariant::fromValue(quint32(1));
        fake->moveToThread(&portalThread);
        auto stop = qScopeGuard([&] {
            server.unregisterObject(path);
            QMetaObject::invokeMethod(fake, [fake] { delete fake; }, Qt::BlockingQueuedConnection);
            portalThread.quit();
            portalThread.wait();
        });
        bool registered = false;
        QMetaObject::invokeMethod(
            fake, [&] { registered = server.registerObject(path, fake, QDBusConnection::ExportAllSlots | QDBusConnection::ExportAllSignals); },
            Qt::BlockingQueuedConnection);
        QVERIFY(registered);
        QVERIFY(server.registerService(service));

        QTemporaryDir cacheDir;
        QVERIFY(cacheDir.isValid());
        const QString cacheFile = cacheDir.filePath(QStringLiteral("portal-scheme.txt"));
        {
            QFile out(cacheFile);
            QVERIFY(out.open(QIODevice::WriteOnly));
            out.write("light\n");
        }

        int created = 0;
        S initialSeen = S::Unknown;
        ui::theme::useSchemeCache(cacheFile);
        ui::theme::forceSystemScheme(std::nullopt);
        ui::theme::forcePlatformScheme(S::Unknown);
        ui::theme::setPortalFactory([&](QObject *parent, S initial) {
            ++created;
            initialSeen = initial;
            return new PortalColourScheme(client, parent, initial);
        });
        auto restore = qScopeGuard([] {
            ui::theme::setPortalFactory({});
            ui::theme::useSchemeCache({});
            ui::theme::forcePlatformScheme(std::nullopt);
            ui::theme::useSettings(nullptr);
            ui::theme::forceSystemScheme(Qt::ColorScheme::Unknown);
        });

        ui::SettingsStore store;
        store.setValue(QLatin1String(ui::theme::kFollowSystemSetting), false);
        store.setValue(QLatin1String(ui::theme::kThemeSetting), ui::theme::codeName(Code::Dark));
        ui::theme::useSettings(&store);
        QCOMPARE(created, 0);
        QCOMPARE(fake->reads.load(), 0);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));

        store.setValue(QLatin1String(ui::theme::kFollowSystemSetting), true);
        QCOMPARE(created, 1);
        QCOMPARE(initialSeen, S::Light);
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));
        QTRY_COMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        QCOMPARE(fake->reads.load(), 1);
        QFile cached(cacheFile);
        QVERIFY(cached.open(QIODevice::ReadOnly));
        QCOMPARE(cached.readAll(), QByteArray("dark\n"));
#endif
    }

    void highContrastPickersSetThreeRoles()
    {
        QVariantMap values{{QStringLiteral("appearance.colours"),
                            QStringList{QStringLiteral("highContrastBlack/accent=#000080"),
                                        QStringLiteral("highContrastBlack/text=#FFD000"),
                                        QStringLiteral("highContrastBlack/line=#00FF00"),
                                        QStringLiteral("highContrastBlack/select=#FF0000"),
                                        QStringLiteral("highContrastWhite/accent=not a colour")}}};
        const auto choice = ui::theme::choiceFrom([&](const char *id) { return values.value(QLatin1String(id)); });
        const auto base = roles(Code::HighContrastBlack, ui::theme::choiceFrom([](const char *) { return QVariant(); }));
        const auto black = roles(Code::HighContrastBlack, choice);
        QCOMPARE(black.accent, hex(0x000080));
        QCOMPARE(black.text, hex(0xFFD000));
        QCOMPARE(black.line, hex(0x00FF00));
        QCOMPARE(black.onAccent, hex(0xFFFFFF));
        QCOMPARE(black.background, base.background);
        QCOMPARE(black.select, base.select);
        QCOMPARE(black.focus, hex(0xFFD000));
        QCOMPARE(black.disabled, base.disabled);
        QCOMPARE(roles(Code::HighContrastWhite, choice).accent, hex(0x0037B3));
        QCOMPARE(roles(Code::HighContrastWhite, choice).text, hex(0x000000));
        QCOMPARE(black.control, hex(0x00FF00));
        QCOMPARE(roles(Code::Dark, choice), roles(Code::Dark));
    }

    void choiceDefaults()
    {
        const auto choice = ui::theme::choiceFrom([](const char *id) {
            return QLatin1String(id) == QLatin1String("appearance.theme") ? QVariant(QStringLiteral("LightSentro"))
                                                                         : QVariant(QStringLiteral("x"));
        });
        QCOMPARE(choice.theme, QStringLiteral("dark"));
        QCOMPARE(choice.pair, (ui::theme::Choice{}.pair));
        QCOMPARE(ui::Theme().accentChoice(choice.accents, QStringLiteral("dark")), QStringLiteral("green"));
        QCOMPARE(ui::theme::choiceFrom([](const char *) { return QVariant(); }).followSystem, true);
        for (const auto code : ui::theme::kCodes)
            QCOMPARE(ui::theme::codeFromName(ui::theme::codeName(code)), std::optional(code));
        QVERIFY(!ui::theme::codeFromName(QStringLiteral("highContrast")));
    }

    void contentColoursAreFixedPerTheme()
    {
        const application::AudioDisplayOptions legacy;
        const auto dark = ui::theme::content(Code::Dark, ui::theme::Choice{});
        auto expected = legacy;
        expected.selectionBackground = expected.selectionModified = 0x379CDBC9;
        expected.waveformSelected = 0xFF9CDBC9;
        auto actual = legacy;
        ui::theme::applyAudioColours(actual, dark.audio);
        QCOMPARE(actual.background, 0xFF36393Eu);
        QCOMPARE(actual.spectrumEcho, 0xFF674FD7u);
        using O = application::AudioDisplayOptions;
        for (const auto member : {&O::background, &O::lineStart, &O::lineEnd, &O::inactiveBoundary, &O::cursor,
                                  &O::secondBoundaries, &O::keyframe, &O::selectionBackground, &O::selectionModified,
                                  &O::inactiveBackground, &O::waveform, &O::waveformInactive, &O::waveformModified,
                                  &O::waveformSelected, &O::timescaleBackground, &O::timescaleText, &O::spectrumBackground,
                                  &O::spectrumEcho, &O::spectrumInner, &O::lineBoundaryMark, &O::syllableBoundaries,
                                  &O::syllableText})
            QCOMPARE(actual.*member, expected.*member);
        QCOMPARE(dark.comparison, (std::array{hex(0x2700FF), hex(0x272B32), hex(0x3A3E45), hex(0x003176), hex(0x3662A1)}));
        QCOMPARE(dark.spellcheck, hex(0xFF6B6B));
        const auto light = ui::theme::content(Code::Light, ui::theme::Choice{});
        QCOMPARE(light.comparison, (std::array{hex(0xFFFFFF), hex(0xFF000C), hex(0xB7AC00), hex(0x9C0000), hex(0x817900)}));
        QCOMPARE(light.spellcheck, hex(0xD70000));
        QCOMPARE(dark.grammar, hex(0x6EA8FE));
        QCOMPARE(light.grammar, hex(0x1A56DB));
        for (const auto code : {Code::Dark, Code::Light, Code::HighContrastWhite, Code::HighContrastBlack}) {
            const auto r = roles(code, ui::theme::choiceFrom([](const char *) { return QVariant(); }));
            const auto c = ui::theme::content(code, ui::theme::Choice{});
            QVERIFY2(contrastRatio(c.grammar, r.field) >= 3.0, qPrintable(ui::theme::codeName(code)));
            for (const QColor &under : {r.field, r.panel, c.gridAlternate})
                QVERIFY2(contrastRatio(c.spellcheck, under) >= 3.0, qPrintable(ui::theme::codeName(code)));
            QVERIFY(c.grammar != c.spellcheck);
        }
        QCOMPARE(ui::theme::content(Code::HighContrastWhite, ui::theme::Choice{}).grammar, hex(0x0000C8));
        QCOMPARE(ui::theme::content(Code::HighContrastBlack, ui::theme::Choice{}).grammar, hex(0xFFFF00));
        QCOMPARE(dark.syntax, (std::array{roles(Code::Dark).text, hex(0x8791FD), hex(0x00C3FF), hex(0x00C3FF),
                                          hex(0x0076FF), hex(0xADABAB), hex(0xBDB76B), hex(0xFB4544), hex(0x00C3FF),
                                          hex(0x8D80D3), hex(0x11A243), hex(0x4EC9B0), hex(0xE5A0D9)}));
        QCOMPARE(light.syntax, (std::array{roles(Code::Light).text, hex(0x7E3B00), hex(0x787600), hex(0x787600),
                                           hex(0x34C200), hex(0x817F7F), hex(0xBDB76B), hex(0xFB4544), hex(0x00C3FF),
                                           hex(0x8D80D3), hex(0x11A243), hex(0x00796B), hex(0xAD1457)}));
        for (const auto code : {Code::HighContrastWhite, Code::HighContrastBlack}) {
            const auto r = roles(code, ui::theme::choiceFrom([](const char *) { return QVariant(); }));
            const auto c = ui::theme::content(code, ui::theme::Choice{});
            QCOMPARE(c.syntax[0], r.text);
            QVERIFY(c.syntax[std::size_t(core::syntax::Role::DrawingX)] !=
                    c.syntax[std::size_t(core::syntax::Role::DrawingY)]);
            for (const QColor &colour : c.syntax)
                QVERIFY2(contrastRatio(colour, r.field) >= 4.5,
                         qPrintable(ui::theme::codeName(code) + QLatin1Char(' ') + colour.name()));
        }
        ui::theme::Choice choice;
        choice.accents = {QStringLiteral("dark=blue")};
        const auto blue = ui::theme::content(Code::Dark, choice);
        const QColor accent = ui::theme::accent(true, QStringLiteral("blue")).accent;
        QCOMPARE(blue.audio.waveformSelected, accent.rgba());
        QCOMPARE(blue.audio.selectionBackground, (accent.rgba() & 0x00FFFFFFu) | 0x37000000u);
        QCOMPARE(blue.comparisonSelection, QColor(accent.red(), accent.green(), accent.blue(), 75));
        QCOMPARE(blue.audio.background, dark.audio.background);
        QCOMPARE(blue.audio.cursor, dark.audio.cursor);
        QCOMPARE(blue.comparison, dark.comparison);
        for (const auto code : {Code::Light, Code::HighContrastWhite, Code::HighContrastBlack}) {
            const auto c = ui::theme::content(code, ui::theme::Choice{});
            const double minimum = ui::theme::isHighContrast(code) ? 4.5 : 3.0;
            const auto colour = [](std::uint32_t argb) { return QColor::fromRgba(argb); };
            QVERIFY2(contrastRatio(colour(c.audio.waveform), colour(c.audio.background)) >= minimum,
                     qPrintable(ui::theme::codeName(code)));
            QVERIFY2(contrastRatio(colour(c.audio.timescaleText), colour(c.audio.timescaleBackground)) >= 4.5,
                     qPrintable(ui::theme::codeName(code)));
            QVERIFY2(contrastRatio(colour(c.audio.cursor), colour(c.audio.background)) >= 3.0,
                     qPrintable(ui::theme::codeName(code)));
        }
    }

    void portColoursTellTypesApartExceptInHighContrast()
    {
        for (const auto code : {Code::Dark, Code::Light, Code::HighContrastWhite, Code::HighContrastBlack}) {
            const auto r = roles(code, ui::theme::choiceFrom([](const char *) { return QVariant(); }));
            const auto c = ui::theme::content(code, ui::theme::Choice{});
            for (const QColor &colour : c.ports)
                QVERIFY2(contrastRatio(colour, r.field) >= 3.0,
                         qPrintable(ui::theme::codeName(code) + QLatin1Char(' ') + colour.name()));
            std::set<QRgb> distinct;
            for (const QColor &colour : c.ports)
                distinct.insert(colour.rgba());
            QCOMPARE(int(distinct.size()), ui::theme::isHighContrast(code) ? 1 : int(c.ports.size()));
        }
    }

    void profilePreviewAndPalette()
    {
        ui::SettingsStore store;
        const QPalette before = QGuiApplication::palette();
        auto restore = qScopeGuard([&] {
            ui::theme::useSettings(nullptr);
            QGuiApplication::setPalette(before);
        });
        ui::theme::useSettings(&store);
        QObject context;
        int changes = 0;
        ui::theme::onChanged(&context, [&] { ++changes; });
        const auto window = [] { return QGuiApplication::palette().color(QPalette::Window); };
        QCOMPARE(window(), hex(0x1E2127));
        QCOMPARE(QGuiApplication::palette().color(QPalette::Highlight), hex(0x9CDBC9));
        QCOMPARE(QGuiApplication::palette().color(QPalette::Disabled, QPalette::WindowText), hex(0x737B85));
        store.setValue(QStringLiteral("audio.spectrumOn"), true);
        QCOMPARE(changes, 0);
        store.setValue(QStringLiteral("appearance.accents"), QStringList{QStringLiteral("dark=gold")});
        QCOMPARE(changes, 1);
        QCOMPARE(QGuiApplication::palette().color(QPalette::Accent), ui::theme::accent(true, QStringLiteral("gold")).accent);
        ui::theme::preview({{QStringLiteral("appearance.theme"), QStringLiteral("light")},
                            {QStringLiteral("appearance.followSystem"), false}});
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Light));
        QCOMPARE(window(), hex(0xFFFFFF));
        QCOMPARE(store.value(QStringLiteral("appearance.theme")).toString(), QStringLiteral("dark"));
        ui::theme::endPreview();
        QCOMPARE(ui::theme::current().id, ui::theme::codeName(Code::Dark));
        QCOMPARE(window(), hex(0x1E2127));
        QCOMPARE(ui::theme::current().roles.accent, ui::theme::accent(true, QStringLiteral("gold")).accent);
        ui::theme::useSettings(nullptr);
        QCOMPARE(ui::theme::current().roles.accent, hex(0x9CDBC9));
    }

    void themeSingletonExposesTheRoles()
    {
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import Hikari.Ui
QtObject {
    property color accent: Theme.accent
    property color panel: Theme.panel
    property color successFill: Theme.successFill
    property color dangerFill: Theme.dangerFill
    property string code: Theme.code
    property bool dark: Theme.dark
    property bool highContrast: Theme.highContrast
    property var themes: Theme.themes()
    property var accents: Theme.accents(false)
    property var picks: Theme.picks("highContrastWhite")
    property var lightRoles: Theme.rolesOf("light", {"appearance.accents": ["light=purple"]})
}
)", QUrl(QStringLiteral("qrc:/k2-test.qml")));
        std::unique_ptr<QObject> object(component.create());
        QVERIFY2(object, qPrintable(component.errorString()));
        QCOMPARE(object->property("accent").value<QColor>(), hex(0x9CDBC9));
        QCOMPARE(object->property("code").toString(), QStringLiteral("dark"));
        QVERIFY(object->property("dark").toBool());
        QVERIFY(!object->property("highContrast").toBool());
        const auto themes = object->property("themes").toList();
        QCOMPARE(themes.size(), 4);
        QCOMPARE(themes[2].toMap().value(QStringLiteral("name")).toString(), QStringLiteral("High contrast white"));
        const auto accents = object->property("accents").toList();
        QCOMPARE(accents.size(), 7);
        QCOMPARE(accents[3].toMap().value(QStringLiteral("accent")).value<QColor>(), hex(0x145C4C));
        QVERIFY(accents[3].toMap().value(QStringLiteral("contrast")).toDouble() > 6.4);
        const auto picks = object->property("picks").toList();
        QCOMPARE(picks.size(), 3);
        QCOMPARE(picks[1].toMap().value(QStringLiteral("name")).toString(), QStringLiteral("Text and icons"));
        QCOMPARE(picks[0].toMap().value(QStringLiteral("defaultColour")).toString(), QStringLiteral("#0037B3"));
        QCOMPARE(object->property("lightRoles").toMap().value(QStringLiteral("accent")).value<QColor>(),
                 ui::theme::accent(false, QStringLiteral("purple")).accent);
        QCOMPARE(object->property("successFill").value<QColor>().rgba(), QRgb(0x244DBA4D));
        QCOMPARE(object->property("dangerFill").value<QColor>().rgba(), QRgb(0x2EFFADAD));
        auto restore = qScopeGuard([] { ui::theme::endPreview(); });
        ui::theme::preview({{QStringLiteral("appearance.theme"), QStringLiteral("highContrastBlack")},
                            {QStringLiteral("appearance.followSystem"), false}});
        QCOMPARE(object->property("accent").value<QColor>(), hex(0xFFFF00));
        QCOMPARE(object->property("panel").value<QColor>(), hex(0x080808));
        QCOMPARE(object->property("successFill").value<QColor>(), hex(0x080808));
        QCOMPARE(object->property("dangerFill").value<QColor>(), hex(0x080808));
        QVERIFY(object->property("highContrast").toBool());
    }

    void controlsOutlineInTheBoundaryColour()
    {
        QCOMPARE(QQuickStyle::name(), QStringLiteral("HikariStyle"));
        ui::SettingsStore store;
        const QPalette before = QGuiApplication::palette();
        auto restore = qScopeGuard([&] {
            ui::theme::useSettings(nullptr);
            QGuiApplication::setPalette(before);
        });
        ui::theme::useSettings(&store);
        store.setValue(QStringLiteral("appearance.followSystem"), false);
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import QtQuick.Controls
Window {
    width: 400; height: 400
    property var outlines: [button.background.border.color, toolButton.background.border.color,
        field.background.border.color, area.background.border.color, spin.background.border.color,
        combo.background.border.color, check.indicator.border.color, radio.indicator.border.color,
        group.background.border.color, frame.background.border.color, menu.background.border.color,
        tab.background.border.color, tabBar.background.children[0].color, slider.background.color,
        slider.handle.border.color, off.background.border.color, offField.background.border.color]
    // A control the style leaves alone is Fusion's (the qmldir's fallback),
    // not Basic's: Fusion's switch indicator is its SwitchIndicator item.
    property string switchIndicator: String(toggle.indicator)
    Column {
        Button { id: button; text: "B" }
        ToolButton { id: toolButton; text: "T" }
        TextField { id: field }
        TextArea { id: area }
        SpinBox { id: spin }
        ComboBox { id: combo; model: ["a"] }
        CheckBox { id: check; text: "c" }
        RadioButton { id: radio; text: "r" }
        GroupBox { id: group; title: "g" }
        Frame { id: frame }
        TabBar { id: tabBar; TabButton { id: tab; text: "t" } }
        Menu { id: menu; objectName: "menu" }
        Slider { id: slider }
        Switch { id: toggle }
        Button { id: off; text: "off"; enabled: false }
        TextField { id: offField; enabled: false }
    }
}
)", QUrl(QStringLiteral("qrc:/k2-controls.qml")));
        std::unique_ptr<QObject> window(component.create());
        QVERIFY2(window, qPrintable(component.errorString()));
        QVERIFY2(window->property("switchIndicator").toString().startsWith(QStringLiteral("SwitchIndicator")),
                 qPrintable(window->property("switchIndicator").toString()));
        for (const Code code : ui::theme::kCodes) {
            store.setValue(QStringLiteral("appearance.theme"), ui::theme::codeName(code));
            const ui::theme::Roles &r = ui::theme::current().roles;
            // The controls take a new application palette an event loop pass later; a closed menu only when it opens.
            QMetaObject::invokeMethod(window->findChild<QObject *>(QStringLiteral("menu")), "open");
            // MUST KILL: expected picks each control by its index in outlines
            const auto expected = [&](qsizetype i) {
                if (i == 1 || (i >= 8 && i <= 12))
                    return r.line;
                if (i == 13)
                    return ui::theme::isHighContrast(code) ? r.muted : r.line;
                if (i >= 15)
                    return r.disabled;
                return r.control;
            };
            const auto drawn = [&] {
                const auto outlines = window->property("outlines").toList();
                for (qsizetype i = 0; i < outlines.size(); ++i)
                    if (outlines[i].value<QColor>() != expected(i))
                        return false;
                return true;
            };
            QTRY_VERIFY_WITH_TIMEOUT(drawn(), 1000);
            const auto outlines = window->property("outlines").toList();
            QCOMPARE(outlines.size(), 17);
            for (qsizetype i = 0; i < outlines.size(); ++i)
                QVERIFY2(outlines[i].value<QColor>() == expected(i),
                         qPrintable(QStringLiteral("%1: control %2 outline %3, expected %4").arg(ui::theme::codeName(code)).arg(i)
                                        .arg(name(outlines[i].value<QColor>()), name(expected(i)))));
            QVERIFY2(lowest(r.control, r) >= 3, qPrintable(ui::theme::codeName(code)));
            if (!ui::theme::isHighContrast(code))
                QVERIFY(r.control != r.line);
            // Fusion's own outline is the window colour darkened 140%.
            const QColor fusion = r.panel.darker(140);
            if (code == Code::Dark || code == Code::HighContrastBlack)
                QVERIFY(contrastRatio(fusion, r.panel) < 1.2);
            if (ui::theme::isHighContrast(code))
                QVERIFY(lowest(r.line, r) >= 7);
        }
        store.setValue(QStringLiteral("appearance.theme"), QStringLiteral("highContrastBlack"));
        store.setValue(QStringLiteral("appearance.colours"), QStringList{QStringLiteral("highContrastBlack/line=#00FF00")});
        QTRY_COMPARE(window->property("outlines").toList().front().value<QColor>(), hex(0x00FF00));
    }

    void actionButtonsAndChipsMatchTheButton()
    {
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import QtQuick.Controls
import Hikari.Ui
Window {
    width: 400; height: 400
    property var heights: [button.height, primary.height, danger.height, chip.height, segments.height]
    property var radii: [button.background.radius, primary.background.radius, danger.background.radius, segments.radius]
    property color chipRest: chip.background.border.color
    property color chipOn: chipNarrowing.background.border.color
    property color control: Theme.control
    property color accent: Theme.accent
    Column {
        Button { id: button; text: "Save" }
        PrimaryButton { id: primary; text: "Save" }
        DangerButton { id: danger; text: "Delete" }
        FilterChip { id: chip; text: "Style" }
        FilterChip { id: chipNarrowing; text: "Style: Default"; on: true }
        SegmentedButtons { id: segments; choices: [{text: "Rules"}, {text: "Changes"}] }
    }
}
)", QUrl(QStringLiteral("qrc:/action-buttons.qml")));
        std::unique_ptr<QObject> window(component.create());
        QVERIFY2(window, qPrintable(component.errorString()));
        const auto heights = window->property("heights").toList();
        for (const QVariant &height : heights)
            QCOMPARE(height.toReal(), heights.front().toReal());
        const auto radii = window->property("radii").toList();
        for (const QVariant &radius : radii)
            QCOMPARE(radius.toReal(), radii.front().toReal());
        QCOMPARE(window->property("chipRest").value<QColor>(), window->property("control").value<QColor>());
        QCOMPARE(window->property("chipOn").value<QColor>(), window->property("accent").value<QColor>());
    }

    void checksAndRadiosTakeTheControlHeight()
    {
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import QtQuick.Controls
import Hikari.Ui
Window {
    width: 400; height: 400
    property var heights: ({"check box": check.height, "bare check box": bare.height, "radio button": radio.height, "combo box": field.height,
                            "check box with 16 px text": tallCheck.height, "combo box with 16 px text": tallField.height})
    property int controlHeight: Theme.controlHeight
    property real markOffset: check.indicator.y + check.indicator.height / 2 - check.height / 2
    property real labelOffset: check.contentItem.y + check.contentItem.height / 2 - check.height / 2
    property real fieldTextOffset: tallField.contentItem.y + tallField.contentItem.height / 2 - tallField.height / 2
    property var outgrown: [hugeCheck.height - hugeCheck.contentItem.implicitHeight, hugeField.height - hugeField.contentItem.contentHeight]
    Column {
        CheckBox { id: check; text: "Show this again" }
        CheckBox { id: bare }
        RadioButton { id: radio; text: "Yours" }
        ComboBox { id: field; model: ["One"] }
        CheckBox { id: tallCheck; text: "Show this again"; font.pixelSize: 16 }
        ComboBox { id: tallField; model: ["One"]; font.pixelSize: 16 }
        CheckBox { id: hugeCheck; text: "Show this again"; font.pixelSize: 40 }
        ComboBox { id: hugeField; model: ["One"]; font.pixelSize: 40 }
    }
}
)", QUrl(QStringLiteral("qrc:/check-heights.qml")));
        std::unique_ptr<QObject> window(component.create());
        QVERIFY2(window, qPrintable(component.errorString()));
        const int controlHeight = window->property("controlHeight").toInt();
        const QVariantMap heights = window->property("heights").toMap();
        for (const auto &[control, height] : heights.asKeyValueRange())
            QVERIFY2(height.toInt() == controlHeight,
                     qPrintable(QStringLiteral("%1 is %2 px, not %3").arg(control).arg(height.toInt()).arg(controlHeight)));
        QCOMPARE(window->property("markOffset").toReal(), 0.0);
        QCOMPARE(window->property("labelOffset").toReal(), 0.0);
        QCOMPARE(window->property("fieldTextOffset").toReal(), 0.0);
        for (const QVariant &room : window->property("outgrown").toList())
            QVERIFY2(room.toReal() >= 0, "text taller than the control height is clipped");
    }

    void aJoinedPrimaryButtonPairHasNoNotchAtTheSeam()
    {
        ui::SettingsStore store;
        auto restore = qScopeGuard([] { ui::theme::useSettings(nullptr); });
        ui::theme::useSettings(&store);
        store.setValue(QStringLiteral("appearance.followSystem"), false);
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import Hikari.Ui
Window {
    width: 200; height: 60
    color: Theme.background
    property color accent: Theme.accent
    property alias apply: apply
    property alias arrow: arrow
    Row {
        x: 10; y: 10
        PrimaryButton { id: apply; text: "Apply"; joinedEdges: Qt.RightEdge }
        PrimaryButton { id: arrow; text: "⌄"; implicitWidth: 24; joinedEdges: Qt.LeftEdge }
    }
}
)", QUrl(QStringLiteral("qrc:/joined-buttons.qml")));
        std::unique_ptr<QObject> created(component.create());
        QVERIFY2(created, qPrintable(component.errorString()));
        auto *window = qobject_cast<QQuickWindow *>(created.get());
        QVERIFY(window);
        window->show();
        QVERIFY(QTest::qWaitForWindowExposed(window));
        auto *apply = window->property("apply").value<QQuickItem *>();
        auto *arrow = window->property("arrow").value<QQuickItem *>();
        auto *divider = arrow->findChild<QQuickItem *>(QStringLiteral("primaryButtonDivider"));
        QVERIFY(divider);
        QCOMPARE(arrow->x(), apply->width());
        const QRectF left = apply->mapRectToScene(QRectF(0, 0, apply->width(), apply->height()));
        const QRectF right = arrow->mapRectToScene(QRectF(0, 0, arrow->width(), arrow->height()));
        const QString sheetDir = qEnvironmentVariable("HIKARI_THEME_SHEET_DIR");
        for (const Code code : ui::theme::kCodes) {
            const QString what = ui::theme::codeName(code);
            store.setValue(QStringLiteral("appearance.theme"), what);
            const ui::theme::Roles r = ui::theme::current().roles;
            QTRY_COMPARE(window->property("accent").value<QColor>(), r.accent);
            const QImage shot = window->grabWindow();
            if (!sheetDir.isEmpty())
                QVERIFY(shot.save(sheetDir + QStringLiteral("/joined-rest-%1.png").arg(what)));
            const qreal dpr = window->effectiveDevicePixelRatio();
            const auto at = [&](qreal x, qreal y) { return shot.pixelColor(QPoint(int(x * dpr), int(y * dpr))); };
            const auto accentShare = [&](const QColor &c) {
                const double dr = r.accent.redF() - r.background.redF(), dg = r.accent.greenF() - r.background.greenF(),
                             db = r.accent.blueF() - r.background.blueF();
                return ((c.redF() - r.background.redF()) * dr + (c.greenF() - r.background.greenF()) * dg + (c.blueF() - r.background.blueF()) * db) /
                       (dr * dr + dg * dg + db * db);
            };
            for (const qreal x : {left.right() - 0.5, right.left() + 0.5})
                for (const qreal y : {left.top() + 0.5, left.bottom() - 0.5})
                    QVERIFY2(at(x, y) == r.accent,
                             qPrintable(QStringLiteral("%1 seam %2,%3 is %4").arg(what).arg(x).arg(y).arg(at(x, y).name())));
            QVERIFY2(accentShare(at(left.left() + 0.5, left.top() + 0.5)) < 0.5, qPrintable(what));
            QVERIFY2(accentShare(at(right.right() - 0.5, right.top() + 0.5)) < 0.5, qPrintable(what));
            for (QQuickItem *half : {apply, arrow}) {
                half->setProperty("down", true);
                const QColor pressed = half->property("background").value<QQuickItem *>()->property("color").value<QColor>();
                QVERIFY(pressed != r.accent);
                const QImage held = window->grabWindow();
                if (!sheetDir.isEmpty())
                    QVERIFY(held.save(sheetDir + QStringLiteral("/joined-pressed-%1-%2.png").arg(half == apply ? "apply" : "arrow", what)));
                const qreal x = half == apply ? left.right() - 0.5 : right.left() + 0.5;
                for (const qreal y : {left.top() + 0.5, left.top() + 2.5, left.bottom() - 0.5}) {
                    const QColor seen = held.pixelColor(QPoint(int(x * dpr), int(y * dpr)));
                    QVERIFY2(seen.rgb() == pressed.rgb(), qPrintable(QStringLiteral("%1 pressed seam %2,%3 is %4 not %5")
                                                             .arg(what).arg(x).arg(y).arg(seen.name(), pressed.name())));
                }
                half->setProperty("down", QVariant());
                QTRY_VERIFY(!half->property("down").toBool());
            }
            QVERIFY2(divider->isVisible(), qPrintable(what));
            const QColor line = divider->property("color").value<QColor>();
            QCOMPARE(line.rgb(), r.onAccent.rgb());
            QVERIFY2(qAbs(line.alphaF() - (ui::theme::isHighContrast(code) ? 1.0 : 0.4)) < 0.01,
                     qPrintable(QStringLiteral("%1 divider alpha %2").arg(what).arg(line.alphaF())));
        }
        QVERIFY(!apply->findChild<QQuickItem *>(QStringLiteral("primaryButtonDivider"))->isVisible());

        store.setValue(QStringLiteral("appearance.theme"), ui::theme::codeName(Code::Light));
        for (QQuickItem *half : {apply, arrow}) {
            half->forceActiveFocus(Qt::TabFocusReason);
            auto *ring = half->property("background").value<QQuickItem *>()->findChild<QQuickItem *>(QStringLiteral("focusRing"));
            QTRY_VERIFY(ring->isVisible());
            QCOMPARE(ring->property("radius").toReal(), 0.0);
            const QRectF drawn = ring->mapRectToScene(QRectF(0, 0, ring->width(), ring->height()));
            QCOMPARE(drawn, (half == apply ? left : right).adjusted(-1, -1, 1, 1));
            if (!sheetDir.isEmpty())
                QVERIFY(window->grabWindow().save(sheetDir + (half == apply ? QStringLiteral("/joined-focus-apply.png")
                                                                            : QStringLiteral("/joined-focus-arrow.png"))));
        }
    }

    void comboBoxFieldCarriesTheBoxName()
    {
        QCOMPARE(QQuickStyle::name(), QStringLiteral("HikariStyle"));
        const bool wasActive = QAccessible::isActive();
        QAccessible::setActive(true);
        auto restore = qScopeGuard([&] { QAccessible::setActive(wasActive); });
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import QtQuick.Controls
Window {
    width: 400; height: 200
    property string choiceName: "Which lines"
    Column {
        ComboBox { objectName: "choice"; model: ["All lines", "Selected lines"]; Accessible.name: choiceName }
        ComboBox { objectName: "editable"; editable: true; model: ["one"]; Accessible.name: "Search text:" }
    }
}
)", QUrl(QStringLiteral("qrc:/k1-combo-names.qml")));
        std::unique_ptr<QObject> window(component.create());
        QVERIFY2(window, qPrintable(component.errorString()));
        const auto field = [&](const char *box) -> QAccessibleInterface * {
            auto *combo = window->findChild<QQuickItem *>(QLatin1String(box));
            if (!combo)
                return nullptr;
            auto *content = combo->property("contentItem").value<QQuickItem *>();
            return content ? QAccessible::queryAccessibleInterface(content) : nullptr;
        };
        for (const auto &[box, name] : {std::pair{"choice", "Which lines"}, std::pair{"editable", "Search text:"}}) {
            QAccessibleInterface *edit = field(box);
            QVERIFY2(edit, box);
            QCOMPARE(edit->role(), QAccessible::EditableText);
            QCOMPARE(edit->text(QAccessible::Name), QString::fromLatin1(name));
            QAccessibleInterface *combo = edit->parent();
            QVERIFY(combo);
            QCOMPARE(combo->role(), QAccessible::ComboBox);
            QCOMPARE(combo->text(QAccessible::Name), QString::fromLatin1(name));
        }
        window->setProperty("choiceName", QStringLiteral("Lines"));
        QCOMPARE(field("choice")->text(QAccessible::Name), QStringLiteral("Lines"));
    }

    void keyboardFocusRingInTheTextColour()
    {
        ui::SettingsStore store;
        const QPalette before = QGuiApplication::palette();
        auto restore = qScopeGuard([&] {
            ui::theme::useSettings(nullptr);
            QGuiApplication::setPalette(before);
        });
        ui::theme::useSettings(&store);
        store.setValue(QStringLiteral("appearance.followSystem"), false);
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import QtQuick.Controls
Window {
    width: 400; height: 900; visible: true
    color: palette.window
    property var controls: [button, toolButton, combo, check, radio, field, area, spin, tab, slider]
    property var outlines: [button.background.border.color, toolButton.background.border.color,
        combo.background.border.color, check.indicator.border.color, radio.indicator.border.color]
    property color defaultOutline: primary.background.border.color
    property color fieldOutline: field.background.border.color
    property color paletteText: button.palette.windowText
    property Item primary: primary
    Column {
        x: 40; y: 20; spacing: 16
        Button { id: button; text: "B" }
        ToolButton { id: toolButton; text: "T" }
        ComboBox { id: combo; model: ["a"] }
        CheckBox { id: check; text: "c" }
        RadioButton { id: radio; text: "r" }
        TextField { id: field }
        TextArea { id: area; text: "a" }
        SpinBox { id: spin }
        TabBar { width: 200; TabButton { id: tab; text: "t" } TabButton { text: "u" } }
        Slider { id: slider }
        Button { id: primary; text: "P"; highlighted: true }
    }
}
)", QUrl(QStringLiteral("qrc:/k2-focus.qml")));
        std::unique_ptr<QObject> object(component.create());
        QVERIFY2(object, qPrintable(component.errorString()));
        auto *window = qobject_cast<QQuickWindow *>(object.get());
        QVERIFY(window);
        window->requestActivate();
        QVERIFY(QTest::qWaitForWindowActive(window));
        QList<QQuickItem *> controls;
        for (const QVariant &c : object->property("controls").toList())
            controls.append(c.value<QQuickItem *>());
        QCOMPARE(controls.size(), 10);
        enum { Check = 3, Radio = 4, Field = 5, Tab = 8, Slider = 9 };
        const auto ring = [&](qsizetype i) { return controls[i]->findChild<QQuickItem *>(QStringLiteral("focusRing")); };
        for (qsizetype i = 0; i < controls.size(); ++i)
            QVERIFY2(ring(i), qPrintable(QStringLiteral("control %1 has no focus ring").arg(i)));
        const auto outline = [&](qsizetype i) { return object->property("outlines").toList()[i].value<QColor>(); };
        const auto colour = [&](const char *name) { return object->property(name).value<QColor>(); };
        const auto ringColour = [&](qsizetype i) {
            return ring(i)->property("border").value<QObject *>()->property("color").value<QColor>();
        };
        const auto sceneRect = [](const QQuickItem *item) {
            return item->mapRectToScene(QRectF(0, 0, item->width(), item->height()));
        };
        auto *primary = object->property("primary").value<QQuickItem *>();
        const auto tabTo = [&](QQuickItem *control) {
            // MUST KILL: tabTo first gives primary mouse focus so each Tab focus is a fresh focus change
            primary->forceActiveFocus(Qt::MouseFocusReason);
            control->forceActiveFocus(Qt::TabFocusReason);
        };
        const auto check = [&](const ui::theme::Roles &r, const QString &what) {
            for (qsizetype i = 0; i < controls.size(); ++i) {
                const QString where = QStringLiteral("%1: control %2").arg(what).arg(i);
                tabTo(controls[i]);
                QTRY_VERIFY2(ring(i)->isVisible(), qPrintable(where));
                for (qsizetype j = 0; j < controls.size(); ++j)
                    if (j != i)
                        QTRY_VERIFY2(!ring(j)->isVisible(), qPrintable(where + QStringLiteral(" and %1").arg(j)));
                // The palette reaches the controls an event loop pass later.
                QTRY_VERIFY2(ringColour(i) == r.text,
                             qPrintable(where + QStringLiteral(" ring %1, text %2").arg(name(ringColour(i)), name(r.text))));
                QCOMPARE(ringColour(i), r.focus);
                QVERIFY2(ringColour(i) != r.accent && ringColour(i) != r.select, qPrintable(where));
                QCOMPARE(ring(i)->property("border").value<QObject *>()->property("width").toInt(), 1);
                const QRectF at = sceneRect(ring(i));
                if (i == Tab) {
                    auto *background = controls[i]->property("background").value<QQuickItem *>();
                    QVERIFY2(sceneRect(controls[i]).contains(at), qPrintable(where));
                    QCOMPARE(at, sceneRect(background).adjusted(1, 1, -1, -1));
                } else {
                    const char *part = i == Slider ? "handle" : i == Check || i == Radio ? "indicator" : nullptr;
                    QCOMPARE(at, sceneRect(part ? controls[i]->property(part).value<QQuickItem *>() : controls[i])
                                     .adjusted(-1, -1, 1, 1));
                }
                const QImage shot = window->grabWindow();
                const qreal dpr = window->effectiveDevicePixelRatio();
                const auto pixelAt = [&](qreal x) {
                    return QPoint(int(std::floor((at.left() + x) * dpr)), int(std::floor((at.top() + at.height() / 2) * dpr)));
                };
                const bool roundRing = i == Radio || i == Slider;
                if (!roundRing)
                    QVERIFY2(shot.pixelColor(pixelAt(0.5)) == r.text,
                             qPrintable(where + QStringLiteral(" drawn %1").arg(name(shot.pixelColor(pixelAt(0.5))))));
                // MUST KILL: the text area is the bare index 6 beside the Field, Tab and Slider enum
                if (i == Tab || i == Field || i == 6)
                    QVERIFY2(shot.pixelColor(pixelAt(1.5)) != r.text,
                             qPrintable(where + QStringLiteral(" 2 wide: %1").arg(name(shot.pixelColor(pixelAt(1.5))))));
                if (i < 5 && i != 1)
                    QTRY_VERIFY2(outline(i) == r.control, qPrintable(where));
            }
            QVERIFY2(colour("defaultOutline") != r.control, qPrintable(what));
            controls[Field]->forceActiveFocus(Qt::MouseFocusReason);
            QTRY_COMPARE(colour("fieldOutline"), colour("defaultOutline"));
            QVERIFY(!ring(Field)->isVisible());
            controls[0]->forceActiveFocus(Qt::MouseFocusReason);
            QTRY_VERIFY(controls[0]->hasActiveFocus());
            QVERIFY2(!ring(0)->isVisible(), qPrintable(what));
        };
        for (const Code code : ui::theme::kCodes) {
            store.setValue(QStringLiteral("appearance.theme"), ui::theme::codeName(code));
            check(ui::theme::current().roles, ui::theme::codeName(code));
            if (QTest::currentTestFailed())
                return;
        }
        store.setValue(QStringLiteral("appearance.colours"), QStringList{QStringLiteral("highContrastBlack/text=#FFD000")});
        tabTo(controls[0]);
        QTRY_COMPARE(ringColour(0), hex(0xFFD000));
        ui::theme::useSettings(nullptr);
        tabTo(controls[0]);
        QTRY_VERIFY(ring(0)->isVisible());
        QTRY_COMPARE(ringColour(0), colour("paletteText"));
    }

    void panelFocusMarkContrast()
    {
        QString report;
        QTextStream out(&report);
        out << "theme | accent | on field | on raised | on panel | on background\n";
        const auto check = [&](Code code, const ui::theme::Roles &r, const QString &accent) {
            const QString what = ui::theme::codeName(code) + QLatin1Char(' ') + accent;
            out << ui::theme::codeName(code) << " | " << accent << " " << name(r.accent);
            const std::pair<const char *, QColor> surfaces[] = {
                {"field", r.field}, {"raised", r.raised}, {"panel", r.panel}, {"background", r.background}};
            for (const auto &[surface, colour] : surfaces) {
                const double ratio = contrastRatio(r.accent, colour);
                out << " | " << QString::number(ratio, 'f', 2);
                QVERIFY2(ratio >= 3.0, qPrintable(what + QStringLiteral(" on %1 %2").arg(QLatin1String(surface)).arg(ratio)));
            }
            out << "\n";
        };
        for (const bool dark : {false, true})
            for (const auto &a : ui::theme::accents(dark)) {
                ui::theme::Choice choice;
                choice.accents = {(dark ? QStringLiteral("dark=") : QStringLiteral("light=")) + a.key};
                const Code code = dark ? Code::Dark : Code::Light;
                check(code, roles(code, choice), a.key);
            }
        const auto defaults = ui::theme::choiceFrom([](const char *) { return QVariant(); });
        for (const Code code : {Code::HighContrastWhite, Code::HighContrastBlack}) {
            const auto r = roles(code, defaults);
            QCOMPARE(r.accent, code == Code::HighContrastBlack ? hex(0xFFFF00) : hex(0x0037B3));
            check(code, r, QStringLiteral("accent pick"));
        }
        qInfo().noquote() << report;
        if (const QString dir = qEnvironmentVariable("HIKARI_THEME_SHEET_DIR"); !dir.isEmpty()) {
            QVERIFY(QDir().mkpath(dir));
            QFile file(dir + QStringLiteral("/k2-focus-mark-contrast.txt"));
            QVERIFY(file.open(QIODevice::WriteOnly | QIODevice::Text));
            file.write(report.toUtf8());
        }
    }

    void swatchSheet()
    {
        constexpr int cell = 150, rowHeight = 112, label = 120;
        QImage sheet(label + 7 * cell, 2 * (rowHeight * 4 + 40) + 20, QImage::Format_ARGB32);
        sheet.fill(Qt::white);
        QPainter p(&sheet);
        p.setRenderHint(QPainter::Antialiasing);
        QFont font = p.font();
        font.setPixelSize(12);
        p.setFont(font);
        QString report;
        QTextStream out(&report);
        int y = 10;
        const char *surfaceNames[] = {"bg", "panel", "raised", "field"};
        for (const bool dark : {false, true}) {
            const Code code = dark ? Code::Dark : Code::Light;
            p.setPen(Qt::black);
            font.setBold(true);
            p.setFont(font);
            p.drawText(QRect(10, y, 600, 24), Qt::AlignVCenter,
                       dark ? QStringLiteral("Dark accents") : QStringLiteral("Light accents"));
            font.setBold(false);
            p.setFont(font);
            y += 30;
            out << (dark ? "Dark" : "Light") << " accents (accent / text on accent / lowest on surfaces / text on selected)\n";
            const auto list = ui::theme::accents(dark);
            for (int s = 0; s < 4; ++s) {
                const auto base = roles(code);
                const QColor surface = surfaces(base)[std::size_t(s)];
                p.fillRect(QRect(0, y, sheet.width(), rowHeight), surface);
                p.setPen(base.muted);
                p.drawText(QRect(10, y, label - 10, rowHeight), Qt::AlignVCenter,
                           QStringLiteral("%1\n%2").arg(QLatin1String(surfaceNames[s]), name(surface)));
                for (std::size_t i = 0; i < list.size(); ++i) {
                    const auto &a = list[i];
                    ui::theme::Choice choice;
                    choice.accents = {(dark ? QStringLiteral("dark=") : QStringLiteral("light=")) + a.key};
                    const auto r = roles(code, choice);
                    const int x = label + int(i) * cell;
                    const QRect button(x + 8, y + 8, cell - 16, 30);
                    p.setPen(Qt::NoPen);
                    p.setBrush(a.accent);
                    p.drawRoundedRect(button, 1, 1);
                    p.setPen(a.onAccent);
                    p.drawText(button, Qt::AlignCenter, a.name);
                    const QRect row(x + 8, y + 44, cell - 16, 22);
                    p.fillRect(row, a.select);
                    p.fillRect(QRect(row.x(), row.y(), 3, row.height()), a.accent);
                    p.setPen(r.text);
                    p.drawText(row.adjusted(8, 0, 0, 0), Qt::AlignVCenter, QStringLiteral("Selected line"));
                    p.setPen(base.text);
                    p.drawText(QRect(x + 8, y + 70, cell - 16, 40), Qt::AlignLeft | Qt::AlignTop,
                               QStringLiteral("%1 %2:1\non it %3:1")
                                   .arg(name(a.accent))
                                   .arg(contrastRatio(a.accent, surface), 0, 'f', 2)
                                   .arg(contrastRatio(a.onAccent, a.accent), 0, 'f', 2));
                    if (s == 0)
                        out << "  " << a.key << " " << name(a.accent) << " / " << name(a.onAccent) << " "
                            << QString::number(contrastRatio(a.onAccent, a.accent), 'f', 2) << ":1 / "
                            << QString::number(lowest(a.accent, r), 'f', 2) << ":1 / "
                            << QString::number(contrastRatio(r.text, a.select), 'f', 2) << ":1\n";
                }
                y += rowHeight;
            }
            y += 10;
        }
        p.end();
        out << "\nRoles (lowest contrast on bg, panel, raised, field)\n";
        const auto defaults = ui::theme::choiceFrom([](const char *) { return QVariant(); });
        for (const auto code : ui::theme::kCodes) {
            const auto r = roles(code, defaults);
            out << ui::theme::codeName(code) << "\n";
            for (std::size_t i = 0; i < ui::theme::kRoleNames.size(); ++i) {
                const QColor c = ui::theme::role(r, i);
                out << "  " << ui::theme::kRoleNames[i] << " " << name(c) << " " << QString::number(lowest(c, r), 'f', 2)
                    << ":1\n";
            }
            out << "  onAccent on accent " << QString::number(contrastRatio(r.onAccent, r.accent), 'f', 2)
                << ":1, text on select " << QString::number(contrastRatio(r.text, r.select), 'f', 2) << ":1\n";
        }
        QVERIFY(!sheet.isNull());
        const QString dir = qEnvironmentVariable("HIKARI_THEME_SHEET_DIR");
        if (dir.isEmpty())
            return;
        QVERIFY(QDir().mkpath(dir));
        QVERIFY(sheet.save(dir + QStringLiteral("/k2-accents.png")));
        QFile text(dir + QStringLiteral("/k2-contrast.txt"));
        QVERIFY(text.open(QIODevice::WriteOnly | QIODevice::Text));
        text.write(report.toUtf8());
    }

    void settingLabelsThatFitStayOnOneLine()
    {
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui
Window {
    width: 700; height: 900
    property alias rows: rows
    ColumnLayout {
        id: rows
        width: 600
        Repeater {
            model: ["Translate to", "Lines of context", "Program font", "Preview text", "Search service", "Thread cap",
                    "Daily cap", "Mode", "Time per character", "Resolution width", "Frame rate", "Trace level",
                    "Kf threshold", "Idle minutes", "Link label", "Cache files limit", "Style catalogue", "New end times"]
            SettingsRow { required property string modelData; text: modelData; TextField {} }
        }
    }
}
)", QUrl(QStringLiteral("qrc:/setting-labels.qml")));
        std::unique_ptr<QObject> created(component.create());
        QVERIFY2(created, qPrintable(component.errorString()));
        auto *window = qobject_cast<QQuickWindow *>(created.get());
        QVERIFY(window);
        window->show();
        QVERIFY(QTest::qWaitForWindowExposed(window));
        QList<QQuickItem *> labels;
        const std::function<void(QQuickItem *)> collect = [&](QQuickItem *item) {
            if (item->objectName() == QLatin1String("settingLabel"))
                labels.append(item);
            for (QQuickItem *child : item->childItems())
                collect(child);
        };
        collect(window->contentItem());
        QCOMPARE(labels.size(), 18);
        for (QQuickItem *label : labels)
            QTRY_VERIFY2(label->property("lineCount").toInt() == 1,
                         qPrintable(QStringLiteral("\"%1\" wraps at %2 px of %3")
                                        .arg(label->property("text").toString())
                                        .arg(label->width())
                                        .arg(label->implicitWidth())));
    }

    void labelsCappedAtTheirOwnWidthKeepTheirLastLetter()
    {
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Hikari.Ui
Window {
    width: 700; height: 900
    ColumnLayout {
        width: 600
        Repeater {
            model: ["Enter applies · Esc reverts", "Also to review", "Copy to catalogue", "Copy to this file", "0:00:01.00 – 0:00:04.50",
                    "Default preset", "Karaoke templater", "video.mkv", "Translation matching", "Typesetting signs"]
            RowLayout {
                required property string modelData
                Layout.fillWidth: true
                Label {
                    objectName: "capped"
                    text: parent.modelData
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                    Layout.maximumWidth: Math.ceil(implicitWidth)
                }
                Item { Layout.fillWidth: true }
            }
        }
    }
}
)", QUrl(QStringLiteral("qrc:/capped-labels.qml")));
        std::unique_ptr<QObject> created(component.create());
        QVERIFY2(created, qPrintable(component.errorString()));
        auto *window = qobject_cast<QQuickWindow *>(created.get());
        QVERIFY(window);
        window->show();
        QVERIFY(QTest::qWaitForWindowExposed(window));
        QList<QQuickItem *> labels;
        const std::function<void(QQuickItem *)> collect = [&](QQuickItem *item) {
            if (item->objectName() == QLatin1String("capped"))
                labels.append(item);
            for (QQuickItem *child : item->childItems())
                collect(child);
        };
        collect(window->contentItem());
        QCOMPARE(labels.size(), 10);
        for (QQuickItem *label : labels)
            QTRY_VERIFY2(!label->property("truncated").toBool(),
                         qPrintable(QStringLiteral("\"%1\" loses its end at %2 px of %3")
                                        .arg(label->property("text").toString())
                                        .arg(label->width())
                                        .arg(label->implicitWidth())));
    }
};

QTEST_MAIN(ThemeTests)

#include "theme_tests.moc"
