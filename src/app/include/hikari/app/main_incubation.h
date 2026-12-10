#pragma once

#include <QList>
#include <QObject>
#include <QPointer>
#include <QQmlError>
#include <QVariantMap>

#include <chrono>
#include <functional>
#include <memory>

class QQmlComponent;
class QQmlEngine;
class QQmlIncubationController;
class QQuickWindow;

namespace hikari::app {

// Finishes what the engine is still incubating, for at most `cap`; returns the objects still incubating.
// Call before the engine is destroyed: an incubation still pending then crashes when its object goes.
int drainIncubation(QQmlEngine &engine, std::chrono::milliseconds cap = std::chrono::milliseconds(500));

// Builds the main window from Main.qml in short slices on the running event loop, so the load never holds
// the main thread for its whole length. The window stays hidden until it is complete and is shown only
// then, so its first frame, and everything Main runs after it, sees a finished window.
class MainIncubation : public QObject {
public:
    struct Hooks {
        // As soon as the window exists: before its bindings and componentComplete, before any frame.
        std::function<void(QQuickWindow &)> created;
        // Complete and still hidden. The window is shown right after this returns.
        std::function<void(QQuickWindow &)> complete;
        // Right after the window is shown.
        std::function<void(QQuickWindow &)> shown;
        std::function<void(const QList<QQmlError> &)> failed;
    };

    MainIncubation(QQmlEngine &engine, QVariantMap properties, Hooks hooks);
    ~MainIncubation() override;

    void start();
    // Null until complete; owned here, so destroy this before the engine.
    QQuickWindow *window() const { return m_window.get(); }
    // Hands the complete window to the caller; window() is null after this.
    QQuickWindow *takeWindow() { return m_window.release(); }

private:
    class Controller;
    class Incubator;

    void create();
    void finish();
    void fail(const QList<QQmlError> &errors);

    QQmlEngine &m_engine;
    QPointer<QQmlEngine> m_engineAlive;
    QQmlIncubationController *m_previousController = nullptr;
    QVariantMap m_properties;
    Hooks m_hooks;
    std::unique_ptr<Controller> m_controller;
    std::unique_ptr<QQmlComponent> m_component;
    std::unique_ptr<Incubator> m_incubator;
    std::unique_ptr<QQuickWindow> m_window;
};

}
